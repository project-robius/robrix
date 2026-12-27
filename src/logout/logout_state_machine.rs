//! Logout State Machine Implementation
//!
//! This module implements a robust logout process using a state machine pattern to ensure
//! reliable session termination and proper resource cleanup.
//!
//! ## Design Rationale
//!
//! The logout process is complex and error-prone due to:
//! - Network operations that can fail or timeout
//! - Resource cleanup that must happen in specific order
//! - UI synchronization across desktop tabs
//! - Matrix SDK objects that can panic during destruction
//! - Need for progress feedback and cancellation support
//!
//! ## Critical Design Points
//!
//! ### Point of No Return (50% completion)
//! Once server logout succeeds or token is invalidated, the session becomes partially
//! destroyed. Any subsequent failures require app restart because:
//! - Server-side session is already terminated
//! - Local token has been invalidated
//! - Partial cleanup state cannot be safely recovered
//!
//! ### Resource Management Strategy
//! - **During logout**: Resources are properly dropped to prevent memory leaks on re-login
//! - **On app exit**: Resources are intentionally leaked to avoid deadpool panic
//! - **Cleanup order**: Dependencies cleared before their dependencies (e.g., cache before runtime)
//!
//! ### Error Recovery Model
//! - **Before PointOfNoReturn**: Recoverable errors restart sync service, user can retry
//! - **After PointOfNoReturn**: All errors become unrecoverable, require app restart
//! - **Special case**: M_UNKNOWN_TOKEN treated as success (token already invalid)
//!
//! ### Async Coordination
//! Uses Arc<Notify> for UI synchronization:
//! - `ClosingTabs`: Wait for desktop tabs to close (5s timeout)
//! - `CleaningAppState`: Wait for UI state cleanup (5s timeout)
//! - All operations have timeout protection to prevent hanging
//!
//! ### Progress Feedback
//! Each state maps to specific completion percentage (10%, 20%, 30%...100%)
//! enabling precise progress bar updates and user feedback.
//!
//! ## State Machine Execution Flow
//!
//! 1. **PreChecking**: Validate CLIENT, SYNC_SERVICE, and access_token existence
//! 2. **StoppingSyncService**: Stop sync service to prevent new data
//! 3. **LoggingOutFromServer**: Call `client.logout()` (60s timeout)
//! 4. **PointOfNoReturn**: Set global flags, delete saved user ID
//! 5. **ClosingTabs**: Close desktop tabs via `MainDesktopUiAction::CloseAllTabs`
//! 6. **CleaningAppState**: Drops globals and signals `LOGOUT_NOTIFY`. The
//!    login loop in `start_matrix_client_login_and_sync` does the actual
//!    teardown of per-session tasks. The tokio runtime stays alive, since
//!    tearing it down here would race with the new client's SQLite setup.
//! 7. **Completed**: Send `LogoutAction::LogoutSuccess`
//!
//! Progress updates are sent via `LogoutAction::ProgressUpdate` for UI feedback.
//! Errors are classified as `Recoverable` or `Unrecoverable` for appropriate handling.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, Notify};
use anyhow::{anyhow, Result};
use makepad_widgets::{Cx, error, log, warning};
use matrix_sdk::{Client, ruma::api::client::uiaa::AuthData};

use crate::home::navigation_tab_bar::NavigationBarAction;
use crate::persistence::{delete_account_data, delete_latest_user_id};
use crate::shared::popup_list::{PopupKind, enqueue_popup_notification};
use crate::sliding_sync::{ApprovalMethod, clear_app_state};
use crate::utils::explain_matrix_error;
use crate::{
    home::main_desktop_ui::MainDesktopUiAction,
    sliding_sync::{get_client, get_sync_service},
};
use super::delete_account_modal::{AccountNotDeleted, DeleteAccountModalAction, HOMESERVER_UNREACHABLE_TEXT};
use super::logout_confirm_modal::{LogoutAction, ClearedComponentType};
use super::logout_errors::{LogoutError, RecoverableError, UnrecoverableError};

/// Represents the current state of the logout process
#[derive(Debug, Clone, PartialEq)]
pub enum LogoutState {
    /// Initial state before logout starts
    Idle,
    /// Checking prerequisites (client, sync service existence)
    PreChecking,
    /// Stopping the sync service
    StoppingSyncService,
    /// Performing server-side logout
    LoggingOutFromServer,
    /// Reached point of no return - session invalidated
    PointOfNoReturn,
    /// Closing UI tabs (desktop only)
    ClosingTabs,
    /// Cleaning up application state.
    CleaningAppState,
    /// Logout completed successfully
    Completed,
    /// Logout failed with error
    Failed(LogoutError),
}

/// Progress information for logout operations
#[derive(Debug, Clone)]
pub struct LogoutProgress {
    pub state: LogoutState,
    pub message: String,
    pub percentage: u8,
    pub started_at: Instant,
    pub step_started_at: Instant,
}

impl LogoutProgress {
    fn new(state: LogoutState, message: String, percentage: u8) -> Self {
        let now = Instant::now();
        Self {
            state,
            message,
            percentage,
            started_at: now,
            step_started_at: now,
        }
    }
    
    fn update(&mut self, state: LogoutState, message: String, percentage: u8) {
        self.state = state;
        self.message = message;
        self.percentage = percentage;
        self.step_started_at = Instant::now();
    }
}

/// How to delete the user's account.
#[derive(Debug, Clone)]
pub struct AccountDeletion {
    /// Proves that the user approved this, which the homeserver may ask for first.
    pub auth: Option<AuthData>,
    /// Whether people who join the user's rooms later can't see the messages that the user sent there.
    #[doc(alias("erase"))]
    pub hide_messages: bool,
}

/// Configuration for logout process
#[derive(Debug, Clone)]
pub struct LogoutConfig {
    /// If set, this deletes the user's account, which ends all of its sessions, instead of only logging out.
    pub account_deletion: Option<AccountDeletion>,
    /// Timeout for closing tabs
    pub tab_close_timeout: Duration,
    /// Timeout for cleaning app state
    pub app_state_cleanup_timeout: Duration,
    /// Timeout for server logout
    pub server_logout_timeout: Duration,
    /// Whether to allow cancellation before point of no return
    pub allow_cancellation: bool,
    /// Whether this is desktop mode
    pub is_desktop: bool,
}

impl Default for LogoutConfig {
    fn default() -> Self {
        Self {
            account_deletion: None,
            tab_close_timeout: Duration::from_secs(5),
            app_state_cleanup_timeout: Duration::from_secs(5),
            server_logout_timeout: Duration::from_secs(60),
            allow_cancellation: true,
            is_desktop: true,
        }
    }
}

/// State machine for managing the logout process
pub struct LogoutStateMachine {
    current_state: Arc<Mutex<LogoutState>>,
    progress: Arc<Mutex<LogoutProgress>>,
    config: LogoutConfig,
    point_of_no_return: Arc<AtomicBool>,
    cancellation_requested: Arc<AtomicBool>,
}

impl LogoutStateMachine {
    pub fn new(config: LogoutConfig) -> Self {
        let initial_progress = LogoutProgress::new(
            LogoutState::Idle,
            "Ready to logout".to_string(),
            0
        );
        
        Self {
            current_state: Arc::new(Mutex::new(LogoutState::Idle)),
            progress: Arc::new(Mutex::new(initial_progress)),
            config,
            point_of_no_return: Arc::new(AtomicBool::new(false)),
            cancellation_requested: Arc::new(AtomicBool::new(false)),
        }
    }
    
    /// Get current state
    pub async fn current_state(&self) -> LogoutState {
        self.current_state.lock().await.clone()
    }
    
    /// Get current progress
    pub async fn progress(&self) -> LogoutProgress {
        self.progress.lock().await.clone()
    }
    
    /// Request cancellation (only works before point of no return)
    pub fn request_cancellation(&self) {
        if !self.point_of_no_return.load(Ordering::Acquire) {
            self.cancellation_requested.store(true, Ordering::Release);
        }
    }
    
    /// Check if cancellation was requested
    fn is_cancelled(&self) -> bool {
        self.cancellation_requested.load(Ordering::Acquire)
    }
    
    /// Transition to a new state
    async fn transition_to(&self, new_state: LogoutState, message: String, percentage: u8) -> Result<()> {
        // Check for cancellation before transitioning
        if self.is_cancelled() && !matches!(new_state, LogoutState::PointOfNoReturn | LogoutState::Failed(_)) {
            let mut state = self.current_state.lock().await;
            *state = LogoutState::Failed(LogoutError::Recoverable(RecoverableError::Cancelled));
            return Err(anyhow!("Logout cancelled by user"));
        }
        
        log!("Logout state transition: {:?} -> {:?}", self.current_state.lock().await.clone(), new_state);
        
        // Update state and progress, then extract values for UI update
        let mut state = self.current_state.lock().await;
        *state = new_state.clone();
        drop(state);
        
        let mut progress = self.progress.lock().await;
        progress.update(new_state, message.clone(), percentage);
        let progress_message = progress.message.clone();
        let progress_percentage = progress.percentage;
        drop(progress);
        
        // Send progress update to UI
        log!("Sending progress update: {} ({}%)", progress_message, progress_percentage);
        Cx::post_action(LogoutAction::ProgressUpdate { 
            message: progress_message,
            percentage: progress_percentage
        });
        
        Ok(())
    }
    
    /// Execute the logout process
    pub async fn execute(&self) -> Result<()> {
        log!("LogoutStateMachine::execute() started");
        
        // Set logout in progress flag
        set_logout_in_progress(true);
        
        // Reset global point of no return flag
        set_logout_point_of_no_return(false);
        
        // Start from Idle state
        self.transition_to(
            LogoutState::PreChecking,
            "Checking prerequisites...".to_string(),
            10
        ).await?;
        
        let user_id = get_client().and_then(|client| client.user_id().map(ToOwned::to_owned));

        // Pre-checks
        if let Err(e) = self.perform_prechecks().await {
            self.transition_to(
                LogoutState::Failed(e.clone()),
                format!("Precheck failed: {}", e),
                0
            ).await?;
            self.handle_error(&e).await;
            return Err(anyhow!(e));
        }
        
        // Stop sync service
        self.transition_to(
            LogoutState::StoppingSyncService,
            "Stopping sync service...".to_string(),
            20
        ).await?;
        
        if let Err(e) = self.stop_sync_service().await {
            self.transition_to(
                LogoutState::Failed(e.clone()),
                format!("Failed to stop sync service: {}", e),
                0
            ).await?;
            self.handle_error(&e).await;
            return Err(anyhow!(e));
        }
        
        // Server logout
        self.transition_to(
            LogoutState::LoggingOutFromServer,
            "Logging out from server...".to_string(),
            30
        ).await?;
        
        match self.perform_server_logout().await {
            Ok(_) => {
                self.point_of_no_return.store(true, Ordering::Release);
                set_logout_point_of_no_return(true);
                self.transition_to(
                    LogoutState::PointOfNoReturn,
                    "Point of no return reached".to_string(),
                    50
                ).await?;
                
                // We delete latest_user_id after reaching LOGOUT_POINT_OF_NO_RETURN:
                // 1. To prevent auto-login with invalid session on next start
                // 2. While keeping session file intact for potential future login
                if let Err(e) = delete_latest_user_id().await {
                    log!("Warning: Failed to delete latest user ID: {}", e);
                }
            }
            Err(e) => {
                if matches!(&e, LogoutError::Recoverable(RecoverableError::TokenAlreadyInvalid)) {
                    log!("Token already invalidated, continuing with logout");
                    self.point_of_no_return.store(true, Ordering::Release);
                    set_logout_point_of_no_return(true);
                    self.transition_to(
                        LogoutState::PointOfNoReturn,
                        "Token already invalidated".to_string(),
                        50
                    ).await?;
                    
                    // Same delete operation as in the success case above
                    if let Err(e) = delete_latest_user_id().await {
                        log!("Warning: Failed to delete latest user ID: {}", e);
                    }
                } else {
                    // Restart sync service since we haven't reached point of no return
                    if let Some(sync_service) = get_sync_service() {
                        sync_service.start().await;
                    }
                    // The session goes on, so it gets its pusher back.
                    crate::push::on_logout_failed();
                    
                    self.transition_to(
                        LogoutState::Failed(e.clone()),
                        format!("Server logout failed: {}", e),
                        0
                    ).await?;
                    self.handle_error(&e).await;
                    return Err(anyhow!(e));
                }
            }
        }
        
        // From here on, all failures are unrecoverable
        
        // Close tabs (desktop only)
        if self.config.is_desktop {
            self.transition_to(
                LogoutState::ClosingTabs,
                "Closing all tabs...".to_string(),
                60
            ).await?;
            
            if let Err(e) = self.close_all_tabs().await {
                let error = LogoutError::Unrecoverable(UnrecoverableError::PostPointOfNoReturnFailure(e.to_string()));
                self.transition_to(
                    LogoutState::Failed(error.clone()),
                    "Failed to close tabs".to_string(),
                    0
                ).await?;
                self.handle_error(&error).await;
                return Err(anyhow!(error));
            }
        }
        
        // Clean app state
        self.transition_to(
            LogoutState::CleaningAppState,
            "Cleaning up application state...".to_string(),
            70
        ).await?;
        
        // All static resources (CLIENT, SYNC_SERVICE, etc.) are defined in the sliding_sync module,
        // so the state machine delegates the cleanup operation to sliding_sync's clear_app_state function
        // rather than accessing these static variables directly from outside the module.
        if let Err(e) = clear_app_state(&self.config).await {
            let error = LogoutError::Unrecoverable(UnrecoverableError::PostPointOfNoReturnFailure(e.to_string()));
            self.transition_to(
                LogoutState::Failed(error.clone()),
                "Failed to clean app state".to_string(),
                0
            ).await?;
            self.handle_error(&error).await;
            return Err(anyhow!(error));
        }

        if self.config.account_deletion.is_some() {
            if let Some(user_id) = user_id {
                delete_account_data(&user_id).await;
            }
            enqueue_popup_notification("Your account was deleted.", PopupKind::Success, Some(5.0));
        }

        self.transition_to(
            LogoutState::Completed,
            "Logout completed successfully".to_string(),
            100
        ).await?;

        // Close the settings screen after logout, since its content
        // is specific to the currently-logged-in user's account.
        Cx::post_action(NavigationBarAction::CloseSettings);

        // Reset logout in progress flag
        set_logout_in_progress(false);
        Cx::post_action(LogoutAction::LogoutSuccess);
        Ok(())
    }
    
    // Individual step implementations
    async fn perform_prechecks(&self) -> Result<(), LogoutError> {
        log!("perform_prechecks started");
        
        // Check client existence
        if get_client().is_none() {
            log!("perform_prechecks: client cleared");
            return Err(LogoutError::Unrecoverable(UnrecoverableError::ComponentsCleared));
        }
        
        // Check sync service
        if get_sync_service().is_none() {
            log!("perform_prechecks: sync service cleared");
            return Err(LogoutError::Unrecoverable(UnrecoverableError::ComponentsCleared));
        }
        log!("perform_prechecks: sync service exists");
        
        // Check access token
        if let Some(client) = get_client() {
            if client.access_token().is_none() {
                log!("perform_prechecks: no access token");
                return Err(LogoutError::Recoverable(RecoverableError::NoAccessToken));
            }
            log!("perform_prechecks: access token exists");
        }
        
        log!("perform_prechecks completed successfully");
        Ok(())
    }
    
    async fn stop_sync_service(&self) -> Result<(), LogoutError> {
        if let Some(sync_service) = get_sync_service() {
            sync_service.stop().await;
            Ok(())
        } else {
            Err(LogoutError::Unrecoverable(UnrecoverableError::ComponentsCleared))
        }
    }
    
    async fn perform_server_logout(&self) -> Result<(), LogoutError> {
        let Some(client) = get_client() else {
            return Err(LogoutError::Unrecoverable(UnrecoverableError::ComponentsCleared));
        };
        if let Some(deletion) = &self.config.account_deletion {
            return self.delete_account(&client, deletion).await
                .map_err(|reason| LogoutError::Recoverable(RecoverableError::AccountNotDeleted(reason)));
        }
        // The homeserver would keep pushing to this device until it finds out the session is gone.
        crate::push::delete_pusher_before_logout().await;
        
        match tokio::time::timeout(
            self.config.server_logout_timeout,
            client.logout()
        ).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => {
                error!("The server failed to log us out: {e:?}");
                Err(LogoutError::Recoverable(if e.to_string().contains("M_UNKNOWN_TOKEN") {
                    RecoverableError::TokenAlreadyInvalid
                } else {
                    RecoverableError::ServerLogoutFailed(explain_matrix_error(&e))
                }))
            }
            Err(_) => Err(LogoutError::Recoverable(RecoverableError::Timeout("Server logout timed out".to_string()))),
        }
    }
    
    /// Asks the homeserver to delete the user's account, along with its sessions and pushers.
    async fn delete_account(&self, client: &Client, deletion: &AccountDeletion) -> Result<(), Box<AccountNotDeleted>> {
        let account = client.account();
        let request = account.deactivate(None, deletion.auth.clone(), deletion.hide_messages);
        let error = match tokio::time::timeout(self.config.server_logout_timeout, request).await {
            Ok(Ok(_)) => return Ok(()),
            Ok(Err(e)) => e,
            Err(_) => return Err(AccountNotDeleted::Failed(String::from("Your homeserver took too long to answer.")).into()),
        };
        warning!("The homeserver didn't delete the account: {error:?}");
        let Some(info) = error.as_uiaa_response() else {
            return Err(AccountNotDeleted::Failed(if error.as_client_api_error().is_some() {
                format!("Your homeserver refused to do this: {}", explain_matrix_error(&error))
            } else {
                String::from(HOMESERVER_UNREACHABLE_TEXT)
            }).into());
        };
        let Some(method) = ApprovalMethod::from_uiaa_info(client, info) else {
            return Err(AccountNotDeleted::Failed(String::from(
                "Your homeserver requires an authentication method that Robrix doesn't support. \
                Please ask your homeserver's admins to delete your account."
            )).into());
        };
        // Only a second attempt is a rejection; the first one just finds out what the homeserver needs.
        let error = deletion.auth.is_some().then(|| match (&info.auth_error, &method) {
            (Some(error), _) => format!("Your homeserver rejected that: {}", error.message),
            (None, ApprovalMethod::Password) => String::from("Your homeserver rejected that password."),
            (None, ApprovalMethod::Browser(_)) => String::from("Your homeserver hasn't received your approval yet."),
        });
        Err(AccountNotDeleted::NeedsApproval { method, session: info.session.clone(), error }.into())
    }

    async fn close_all_tabs(&self) -> Result<()> {
        let on_close_all = Arc::new(Notify::new());
        Cx::post_action(MainDesktopUiAction::CloseAllTabs { on_close_all: on_close_all.clone() });
        
        match tokio::time::timeout(self.config.tab_close_timeout, on_close_all.notified()).await {
            Ok(_) => {
                log!("Received signal that all tabs were closed successfully");
                Ok(())
            }
            Err(_) => Err(anyhow!("Timed out waiting for tabs to close")),
        }
    }
    
    /// Handle errors by posting appropriate actions
    async fn handle_error(&self, error: &LogoutError) {
        // Reset logout in progress flag on error (unless we've reached point of no return)
        if !is_logout_past_point_of_no_return() {
            set_logout_in_progress(false);
        }
        
        match error {
            LogoutError::Unrecoverable(UnrecoverableError::ComponentsCleared) => {
                Cx::post_action(LogoutAction::ApplicationRequiresRestart { 
                    cleared_component: ClearedComponentType::Client 
                });
            }
            LogoutError::Recoverable(RecoverableError::Cancelled) => {
                log!("Logout cancelled by user");
                // Don't post failure action for cancellation
            }
            LogoutError::Recoverable(RecoverableError::AccountNotDeleted(reason)) => {
                Cx::post_action(DeleteAccountModalAction::NotDeleted(reason.as_ref().clone()));
            }
            _ => {
                Cx::post_action(LogoutAction::LogoutFailure(error.to_string()));
            }
        }
    }
}

/// Global atomic flag indicating if the logout process has reached the "point of no return"
/// where aborting the logout operation is no longer safe.
static LOGOUT_POINT_OF_NO_RETURN: AtomicBool = AtomicBool::new(false);

/// Global atomic flag indicating if logout is in progress
static LOGOUT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

pub fn is_logout_past_point_of_no_return() -> bool {
    LOGOUT_POINT_OF_NO_RETURN.load(Ordering::Relaxed)
}

pub fn is_logout_in_progress() -> bool {
    LOGOUT_IN_PROGRESS.load(Ordering::Relaxed)
}

fn set_logout_point_of_no_return(value: bool) {
    LOGOUT_POINT_OF_NO_RETURN.store(value, Ordering::Relaxed);
}

fn set_logout_in_progress(value: bool) {
    let prev = LOGOUT_IN_PROGRESS.swap(value, Ordering::Relaxed);
    if prev != value {
        // Emit the action here (only when the value has changed)
        Cx::post_action(LogoutAction::InProgress(value));
    }
}

/// Deletes the user's account and then cleans up like a logout does.
///
/// If the homeserver doesn't delete the account, the user stays logged in.
pub async fn delete_account_with_state_machine(deletion: AccountDeletion, is_desktop: bool) -> Result<()> {
    LogoutStateMachine::new(LogoutConfig {
        account_deletion: Some(deletion),
        is_desktop,
        ..Default::default()
    }).execute().await
}

/// Execute logout using the state machine
pub async fn logout_with_state_machine(is_desktop: bool) -> Result<()> {
    log!("logout_with_state_machine called with is_desktop: {}", is_desktop);
    
    let config = LogoutConfig {
        is_desktop,
        ..Default::default()
    };
    
    let state_machine = LogoutStateMachine::new(config);
    let result = state_machine.execute().await;
    
    log!("logout_with_state_machine finished with result: {:?}", result.is_ok());
    result
}
