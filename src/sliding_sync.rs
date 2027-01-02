use anyhow::{anyhow, bail, Result};
use bitflags::bitflags;
use mime::Mime;
use clap::Parser;
use eyeball::Subscriber;
use eyeball_im::VectorDiff;
use futures_util::{future::{Abortable, OptionFuture, join_all}, pin_mut, stream::{self, FuturesUnordered}, StreamExt};
use imbl::Vector;
use makepad_widgets::{error, log, warning, Cx, SignalToUI, WidgetUid};
use matrix_sdk_base::{crypto::{DecryptionSettings, TrustRequirement}, event_cache::store::{EventCacheStoreLockGuard, EventCacheStoreLockState}, latest_event::LatestEventValue as BaseLatestEventValue};
use matrix_sdk::{
    authentication::oauth::{error::{OAuthDiscoveryError, OAuthError}, registration::{ApplicationType, ClientMetadata, Localized, OAuthGrantType}, OAuthAuthorizationData}, config::RequestConfig, cross_process_lock::CrossProcessLockConfig, encryption::{identities::{Device, ManualVerifyError}, recovery::{IdentityResetHandle, RecoveryError, RecoveryState}, secret_storage::{ImportError, SecretStorageError}, CrossSigningResetAuthType, EncryptionSettings, VerificationState}, event_cache::{EventCacheDropHandles, RoomEventCache, RoomEventCacheUpdate, ThreadEventCache}, event_handler::EventHandlerDropGuard, linked_chunk::LinkedChunkId, media::MediaRequestParameters, room::{edit::EditedContent, reply::Reply, Receipts, RoomMemberRole}, serde_helpers::{extract_relation, extract_thread_root}, ruma::{
        api::{client::{alias::get_alias, authenticated_media::get_media_preview, discovery::get_authorization_server_metadata::v1::{AccountManagementAction, AccountManagementActionData, Prompt}, membership::joined_rooms, profile::{AvatarUrl, DisplayName}, receipt::create_receipt::v3::ReceiptType, session::get_login_types::v3::LoginType, state::get_state_event_for_key, uiaa::{self, AuthData, AuthType, MatrixUserIdentifier, UserIdentifier}}, error::{ErrorKind, RetryAfter}}, events::{
            media_preview_config::MediaPreviewConfigEventContent,
            receipt::{ReceiptThread, ReceiptType as ReceiptEventType},
            relation::RelationType,
            room::{
                encrypted::Relation as EncryptedRelation, member::{MembershipState, RoomMemberEventContent, SyncRoomMemberEvent}, message::{LocationMessageEventContent, MessageType, Relation, RoomMessageEventContent, TextMessageEventContent}, power_levels::{RoomPowerLevels, SyncRoomPowerLevelsEvent}, redaction::SyncRoomRedactionEvent, tombstone::RoomTombstoneEventContent, MediaSource
            }, poll::{unstable_end::UnstablePollEndEventContent, unstable_response::UnstablePollResponseEventContent, unstable_start::{NewUnstablePollStartEventContent, UnstablePollStartContentBlock, UnstablePollStartEventContent}}, AnyMessageLikeEventContent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, MessageLikeEventType, StateEventType
        }, MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedMxcUri, OwnedRoomId, OwnedTransactionId, OwnedUserId, RoomOrAliasId, TransactionId, UserId, serde::Raw
    }, notification_settings::RoomNotificationMode, send_queue::{LocalEcho, LocalEchoContent, RoomSendQueueUpdate, SendQueueUpdate}, sliding_sync::VersionBuilder, store::SerializableEventContent, Client, ClientBuildError, HttpError, OwnedServerName, Room, RoomDisplayName, RoomMemberships, RoomState, SessionChange, SuccessorRoom
};
use matrix_sdk::Error;
#[cfg(not(target_os = "ios"))]
use matrix_sdk::utils::local_server::{LocalServerBuilder, LocalServerResponse};
use matrix_sdk_ui::{
    RoomListService, Timeline, encryption_sync_service, room_list_service::{self, RoomListItem, RoomListLoadingState, filters}, sync_service::{self, SyncService}, timeline::{AttachmentSource, EditError, EventSendState, LatestEventValue, Profile, RedactError, RoomExt, TimelineEventItemId, TimelineFocus, TimelineItem, TimelineItemContent, TimelineReadReceiptTracking, TimelineDetails}
};
#[cfg(not(target_os = "ios"))]
use robius_open::Uri;
use ruma::{EventId, OwnedRoomAliasId, OwnedRoomOrAliasId, RoomId, events::{fully_read::FullyReadEventContent, tag::{TagName, Tags}}, room::JoinRuleSummary};
use rustc_hash::FxBuildHasher;
use serde::{Deserialize, Serialize};
use tokio::{
    runtime::Handle,
    sync::{broadcast, mpsc::{Sender, UnboundedReceiver, UnboundedSender}, oneshot, watch, Notify}, task::JoinHandle, time::{Instant, error::Elapsed},
};
use url::Url;
use std::{borrow::Cow, cmp::{Reverse, max, min}, future::Future, iter::Peekable, ops::{Deref, DerefMut, Not}, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering}}, time::{Duration, SystemTime}};
use std::io;
use hashbrown::{HashMap, HashSet};
use crate::deep_links::{LOGIN_REDIRECT_SCHEME, LOGIN_REDIRECT_URI};
use crate::{
    app::AppStateAction, app_data_dir, cache_dir, is_app_data_shared, avatar_cache::AvatarUpdate, background_time::{BackgroundTime, resume_database_writes}, device_name::{device_name, replace_old_device_name, set_device_name, user_agent}, event_preview::{BeforeText, TextPreview, text_preview_of_poll_with_votes, text_preview_of_raw_timeline_event, text_preview_of_timeline_item}, home::{
        add_room::KnockResultAction, create_room_modal::{CreateRoomAction, NewRoomDetails, create_room}, editing_pane::MessageEdit, event_reaction_list::get_reaction_name, invite_screen::{JoinRoomResultAction, LeaveRoomResultAction}, keyword_highlights::observe_keyword_rules, link_preview::LinkPreviewData, main_desktop_ui::MainDesktopUiAction, navigation_tab_bar::NavigationBarAction, poll::{ChosenPollVote, PollData, PollVoteStatus, poll_end_fallback_text}, poll_editor_modal::{PollEditError, PollEditorModalAction, PollVoters}, room_screen::{InviteResultAction, RoomLink, RoomLinkDestination, RoomLinkResolved, TimelineUpdate}, rooms_list::{self, InvitedRoomInfo, InviterInfo, JoinedRoomInfo, LatestEventPreview, RoomsListUpdate, enqueue_rooms_list_update}, rooms_list_header::{RoomListSyncStatus, RoomsListHeaderAction}, send_status_indicator::{stringify_send_error, stringify_timeline_send_error, upload_percent}, timeline_items::index_of_event, tombstone_footer::SuccessorRoomDetails
    }, image_utils::get_media_upload_info, join_leave_room_modal::{JoinLeaveModalKind, JoinLeaveRoomModalAction}, leftover_rooms_sync::leftover_rooms_handler, login::login_screen::LoginAction, logout::{delete_account_modal::DeleteAccountModalAction, logout_confirm_modal::LogoutAction, logout_state_machine::{AccountDeletion, LogoutConfig, delete_account_with_state_machine, is_logout_in_progress, is_logout_past_point_of_no_return, logout_with_state_machine}}, media_cache::{MediaCacheEntry, MediaCacheEntryRef}, moderation::{self, MemberModeration, ReportTarget, UserMessage}, notifications::{self, ExecutorRequest, ExecutorSender, NotificationKey, NotificationPrefs, NotificationsRequestSender, NotificationsTask, OwnReceipt, PendingAction, PinChanges, RoomAction, SessionEnd, SessionState}, persistence::{self, ClientSessionPersisted, load_app_state}, profile::{
        user_join_date,
        user_profile::UserProfile,
        user_profile_cache::{UserProfileUpdate, enqueue_user_profile_update},
        user_verification_cache::{UserVerificationState, UserVerificationUpdate, enqueue_user_verification_update},
    }, push::{self, PushRequest}, room::{BasicRoomDetails, FetchedRoomPreview, RoomAvatar, RoomPreviewAction, leave_warning::LeaveImpact, membership::{JoinMethod, RemovedBy, RoomMembership, RoomMembershipUpdate, enqueue_room_membership_update}, pinned_messages_list::PinnedMessagesAction, room_members_list::{LISTED_MEMBERSHIPS, RoomMembersChanged, RoomMembersFetchAction}, room_topic::RoomTopic}, room_info_sync::{num_joined_members, room_info_subscriber_handler, set_room_notification_mode}, room_preview_cache::{RoomPreviewUpdate, enqueue_room_preview_update}, settings::{account_settings::AccountManagementUrl, media_preview_config::{RoomMediaRules, get_room_media_rules, handle_media_preview_config_subscriber, observe_room_media_rules, spawn_media_preview_config_writer}, notification_settings::{AccountNotificationRulesChange, spawn_account_notification_rules_handler}}, shared::{
        attachment_download::{MediaDownloadResult, media_source_mxc, stringify_download_error}, avatar::AvatarState, file_upload_modal::{AttachmentUpload, FileUploadAttemptId, FileUploadMetadata}, jump_to_bottom_button::UnreadMessageCount, mention_popup::{MentionItem, RoomMentionCandidate}, mentionable_text_input::MentionMatches, popup_list::{PopupItem, PopupKind, enqueue_popup_item, enqueue_popup_notification}, recent_emojis::{handle_recent_emojis_subscriber, spawn_recent_emoji_writer}, slash_commands::NewMessage
    }, space_service_sync::space_service_loop, threads_list_sync::{get_bundled_thread_summary, threads_list_subscriber_handler}, unreads_sync::unreads_subscriber_handler, utils::{self, AVATAR_THUMBNAIL_FORMAT, MatchQuality, RoomNameId, STORAGE_PROBLEM_TEXT, UNKNOWN_ERROR_TEXT, VecDiff, alias_localpart, explain_matrix_error, get_name_or_alias, stringify_event_cache_error, stringify_http_error, stringify_io_error, stringify_timeline_load_error}, verification::{add_verification_event_handlers_and_sync_client, handle_user_devices_subscriber, handle_user_identities_subscriber}
};

#[derive(Parser, Default)]
struct Cli {
    /// The user ID to login with.
    #[clap(value_parser)]
    user_id: String,

    /// The password that should be used for the login.
    #[clap(value_parser)]
    password: String,

    /// The homeserver to connect to.
    #[clap(value_parser)]
    homeserver: Option<String>,

    /// Set the proxy that should be used for the connection.
    #[clap(short, long)]
    proxy: Option<String>,

    /// Force login screen.
    #[clap(short, long, action)]
    login_screen: bool,

    /// Enable verbose logging output.
    #[clap(short, long, action)]
    verbose: bool,
}

impl std::fmt::Debug for Cli {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cli")
            .field("user_id", &self.user_id)
            .field("password", &"<REDACTED>")
            .field("homeserver", &self.homeserver)
            .field("proxy", &self.proxy)
            .field("login_screen", &self.login_screen)
            .field("verbose", &self.verbose)
            .finish()
    }
}

impl From<LoginByPassword> for Cli {
    fn from(login: LoginByPassword) -> Self {
        Self {
            user_id: login.user_id,
            password: login.password,
            homeserver: login.homeserver,
            proxy: None,
            login_screen: false,
            verbose: false,
        }
    }
}


/// Shared SQLite store config for both `build_client` and `restore_session`,
/// so both code paths can't drift.
pub fn build_sqlite_store_config(
    db_path: &Path,
    passphrase: &str,
) -> matrix_sdk::SqliteStoreConfig {
    matrix_sdk::SqliteStoreConfig::with_low_memory_config(db_path)
        .passphrase(Some(passphrase))
}

/// Fix the SDK to use standard webpki TLS root certificates, only relevant on Android.
///
/// This is necessary because of: <https://github.com/matrix-org/matrix-rust-sdk/pull/6645>.
fn use_android_tls_roots(builder: matrix_sdk::ClientBuilder) -> matrix_sdk::ClientBuilder {
    #[cfg(target_os = "android")]
    let builder = {
        let roots = webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .filter_map(|der| matrix_sdk::reqwest::Certificate::from_der(der.as_ref()).ok())
            .collect();
        builder
            .disable_built_in_root_certificates()
            .add_root_certificates(roots)
    };
    builder
}

/// Returns the proxy that the system's settings choose for `url`, if any.
fn system_proxy(url: &Url) -> Option<robius_proxy::Proxy> {
    // This can take a few seconds if the settings refer to a script, so let another thread take over our tasks.
    tokio::task::block_in_place(|| robius_proxy::proxy_for_url(url.as_str()))
        .inspect_err(|e| warning!("Couldn't get the system's proxy for {url}: {e}."))
        .ok()
        .flatten()
}

/// Creates and returns a `ClientBuilder` configured with every setting Robrix needs.
///
/// `process_name` names this process in the SDK's cross-process locks.
pub(crate) fn base_client_builder(db_path: &Path, passphrase: &str, process_name: &str) -> matrix_sdk::ClientBuilder {
    // The only other process that uses this data is the notification service extension.
    // Without it, we don't need a lock, which the SDK would keep renewing on disk. That's very slow on a hard drive.
    let lock_config = if is_app_data_shared() {
        CrossProcessLockConfig::multi_process(process_name)
    } else {
        CrossProcessLockConfig::SingleProcess
    };
    let store_config = build_sqlite_store_config(db_path, passphrase);
    // Store event and media cache content in the platform's intended cache dir.
    let cache_path = db_path.file_name().map(|name| cache_dir().join(name));

    let builder = Client::builder()
        .sqlite_store_with_config_and_cache_path(store_config, cache_path)
        .cross_process_store_config(lock_config)
        .with_threading_support(matrix_sdk::ThreadingSupport::Enabled {
            with_subscriptions: true,
        })
        .with_decryption_settings(DecryptionSettings {
            sender_device_trust_requirement: TrustRequirement::Untrusted,
        })
        .with_encryption_settings(EncryptionSettings {
            auto_enable_cross_signing: true,
            // `handle_key_backup_subscriber()` downloads all backed-up keys, and this gets any that it missed.
            backup_download_strategy: matrix_sdk::encryption::BackupDownloadStrategy::AfterDecryptionFailure,
            auto_enable_backups: true,
        })
        .with_enable_share_history_on_invite(true)
        .with_enable_automatic_back_pagination(persistence::load_automatic_back_pagination())
        .handle_refresh_tokens()
        .user_agent(user_agent())
        // The settings can change at any time, so this is called for each new connection.
        .custom_proxy(|url| {
            let proxy = system_proxy(url)?;
            log!("Connecting to {url} through the system's proxy, {proxy}.");
            Url::parse(&proxy.url()).ok()
        })
        // Use a 60 second timeout for all requests to the homeserver.
        // Yes, this is a long timeout, but the standard matrix homeserver is often very slow.
        .request_config(RequestConfig::new().timeout(std::time::Duration::from_secs(60)));

    use_android_tls_roots(builder)
}

/// Build a new client.
#[allow(clippy::result_large_err)]
async fn build_client(
    cli: &Cli,
    data_dir: &Path,
) -> Result<(Client, ClientSessionPersisted), ClientBuildError> {
    // Generate a unique subfolder name for the client database,
    // which allows multiple clients to run simultaneously.
    let now = chrono::Local::now();
    let db_subfolder_name: String = format!("db_{}", now.format("%F_%H_%M_%S_%f"));
    let db_path = data_dir.join(&db_subfolder_name);
    log!("Building new client with db at: {}", db_path.display());

    // Eagerly creat the db dir to avoid any issues within the matrix SDK.
    if let Err(e) = tokio::fs::create_dir_all(&db_path).await {
        error!(
            "Failed to pre-create db directory at {}: {e}. Continuing anyway; \
             matrix-sdk-sqlite will retry the create internally.",
            db_path.display(),
        );
    }

    // Generate a random passphrase.
    let passphrase: String = {
        use rand::{Rng, thread_rng};
        thread_rng()
            .sample_iter(rand::distributions::Alphanumeric)
            .take(32)
            .map(char::from)
            .collect()
    };

    // if no homeserver address was provided, we can get it from a full user ID
    let user_id_homeserver = cli.homeserver.is_none()
        .then(|| homeserver_of_user_id(&cli.user_id))
        .flatten();
    let homeserver_url = cli.homeserver.as_deref()
        .or(user_id_homeserver.as_deref())
        .unwrap_or("https://matrix-client.matrix.org/");

    let mut builder = base_client_builder(&db_path, &passphrase, persistence::MAIN_PROCESS_NAME)
        .server_name_or_homeserver_url(homeserver_url)
        // The sliding sync proxy has now been deprecated in favor of native sliding sync.
        .sliding_sync_version_builder(VersionBuilder::DiscoverUnstable);

    if let Some(proxy) = cli.proxy.as_ref() {
        builder = builder.proxy(proxy.clone());
    }

    let client = builder.build().await?;
    persistence::prepare_session_client(&client, persistence::MAIN_PROCESS_NAME).await;
    let homeserver_url =  client.homeserver().to_string();
    Ok((
        client,
        ClientSessionPersisted {
            homeserver: homeserver_url,
            // Store the relative subfolder name only. The absolute path is
            // rebuilt on restore. Avoids baking in a sandbox path that goes
            // stale on iOS (container UUID changes across reinstalls).
            db_path: PathBuf::from(db_subfolder_name),
            passphrase,
        },
    ))
}

/// Logs in to the given Matrix homeserver using the given username and password.
///
/// This function is used by the login screen to log in to the Matrix server.
///
/// Upon success, this function returns the logged-in client and an optional sync token.
async fn login(
    cli: &Cli,
    login_request: LoginRequest,
) -> Result<(Client, Option<String>)> {
    match login_request {
        LoginRequest::LoginByCli | LoginRequest::LoginByPassword(_) => {
            let cli = if let LoginRequest::LoginByPassword(login_by_password) = login_request {
                &Cli::from(login_by_password)
            } else {
                cli
            };
            let (client, client_session) = build_client(cli, app_data_dir()).await?;
            Cx::post_action(LoginAction::Status {
                title: "Authenticating".into(),
                status: format!("Logging in as {}...", cli.user_id),
            });
            // Attempt to login using the CLI-provided username & password.
            client
                .matrix_auth()
                .login_username(&cli.user_id, &cli.password)
                .initial_device_display_name(&device_name("password"))
                .send()
                .await?;
            if client.matrix_auth().logged_in() {
                log!("Logged in successfully.");
                let status = format!("Logged in as {}.\n → Loading rooms...", cli.user_id);
                // enqueue_popup_notification(status.clone());
                enqueue_rooms_list_update(RoomsListUpdate::Status { status });
                if let Err(e) = persistence::save_session(&client, client_session).await {
                    error!("Failed to save session state to storage: {e:?}");
                    enqueue_popup_notification(
                        "Failed to save your login, so you may need to log in again the next time you start Robrix.",
                        PopupKind::Error,
                        None,
                    );
                }
                Ok((client, None))
            } else {
                bail!("BUG: the client isn't logged in as {} even though its login succeeded", cli.user_id);
            }
        }

        LoginRequest::BrowserLoginSuccess(client, client_session) => {
            if let Err(e) = persistence::save_session(&client, client_session).await {
                error!("Failed to save session state to storage: {e:?}");
            }
            Ok((client, None))
        }
    }
}


/// Which direction to paginate in.
///
/// * `Forwards` will retrieve later events (towards the end of the timeline),
///   which only works if the timeline is *focused* on a specific event.
/// * `Backwards`: the more typical choice, in which earlier events are retrieved
///   (towards the start of the timeline), which works in  both live mode and focused mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaginationDirection {
    Forwards,
    Backwards,
}
impl std::fmt::Display for PaginationDirection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Forwards => write!(f, "forwards"),
            Self::Backwards => write!(f, "backwards"),
        }
    }
}

/// The function signature for the callback that gets invoked when media is fetched.
pub type OnMediaFetchedFn = fn(
    &Mutex<MediaCacheEntry>,
    MediaRequestParameters,
    matrix_sdk::Result<Vec<u8>>,
    Option<crossbeam_channel::Sender<TimelineUpdate>>,
);

/// Error types for URL preview operations.
#[derive(Debug)]
pub enum UrlPreviewError {
    /// The Matrix client was not available.
    ClientNotAvailable,
    /// The request to the homeserver failed.
    Request(matrix_sdk::HttpError),
    /// Parsing the preview JSON failed.
    Json(serde_json::Error),
}

impl std::fmt::Display for UrlPreviewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UrlPreviewError::ClientNotAvailable => write!(f, "Matrix client not available"),
            UrlPreviewError::Request(e) => write!(f, "HTTP request failed: {e}"),
            UrlPreviewError::Json(e) => write!(f, "JSON parsing failed: {e}"),
        }
    }
}

impl std::error::Error for UrlPreviewError {}

/// The function signature for the callback that gets invoked when link preview data is fetched.
pub type OnLinkPreviewFetchedFn = fn(
    Arc<Mutex<crate::home::link_preview::TimestampedCacheEntry>>,
    Result<LinkPreviewData, UrlPreviewError>,
    Option<crossbeam_channel::Sender<TimelineUpdate>>,
);


/// Actions emitted in response to a [`MatrixRequest::GenerateMatrixLink`].
#[derive(Clone, Debug)]
pub struct MatrixLinkAction {
    pub room_id: OwnedRoomId,
    /// See [`MatrixRequest::GenerateMatrixLink::copy_to_clipboard`].
    pub copy_to_clipboard: bool,
    /// The generated link, or an error message.
    pub result: Result<String, String>,
}

/// Actions emitted when account data (e.g., avatar, display name) changes.
#[derive(Clone, Debug)]
pub enum AccountDataAction {
    /// The user's avatar was successfully updated or removed.
    AvatarChanged(Option<OwnedMxcUri>),
    /// Failed to update or remove the user's avatar.
    AvatarChangeFailed(String),
    /// The user's display name was successfully updated or removed.
    DisplayNameChanged(Option<String>),
    /// Failed to update the user's display name.
    DisplayNameChangeFailed(String),
    /// Result of [`MatrixRequest::GetOwnDevice`], in a `Box` because `Device` is large.
    /// * `None` if not logged in or the crypto store isn't ready yet.
    OwnDeviceFetched(Option<Box<Device>>),
    /// Result of [`MatrixRequest::GetAccountManagementUrl`].
    AccountManagementUrlFetched(AccountManagementUrl),
}

/// Updates about recovery (secret storage + key backup) and the encryption identity.
#[derive(Clone)]
pub enum RecoveryAction {
    StateChanged(RecoveryState),
    /// Recovery was set up or its key changed; the key is shown once and never logged.
    RecoveryKeyCreated(String),
    /// Another device created the key backup and hasn't shared it with this one yet.
    BackupHeldByOtherDevice,
    /// This device imported its secrets from secret storage.
    Recovered {
        /// `false` if the secret storage doesn't have the keys for verifying this device.
        is_device_verified: bool,
        /// Whether the recovery key no longer matched the key backup, which got replaced with a fresh one.
        is_backup_replaced: bool,
    },
    RecoveryFailed(String),
    /// The homeserver wants the user to approve the identity reset first.
    IdentityResetNeedsApproval(ApprovalMethod),
    IdentityResetDone,
    /// `is_incomplete` means the reset already changed the account before it failed.
    IdentityResetFailed {
        error: String,
        is_incomplete: bool,
    },
    IdentityResetAbandoned,
}
impl std::fmt::Debug for RecoveryAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StateChanged(state) => write!(f, "StateChanged({state:?})"),
            Self::RecoveryKeyCreated(_) => write!(f, "RecoveryKeyCreated(<redacted>)"),
            Self::BackupHeldByOtherDevice => write!(f, "BackupHeldByOtherDevice"),
            Self::Recovered { is_device_verified, is_backup_replaced } => write!(
                f, "Recovered(is_device_verified: {is_device_verified}, is_backup_replaced: {is_backup_replaced})",
            ),
            Self::RecoveryFailed(e) => write!(f, "RecoveryFailed({e})"),
            Self::IdentityResetNeedsApproval(method) => write!(f, "IdentityResetNeedsApproval({method:?})"),
            Self::IdentityResetDone => write!(f, "IdentityResetDone"),
            Self::IdentityResetFailed { error, is_incomplete } => write!(f, "IdentityResetFailed({error}, is_incomplete: {is_incomplete})"),
            Self::IdentityResetAbandoned => write!(f, "IdentityResetAbandoned"),
        }
    }
}

/// How the user can approve a sensitive change to their account,
/// like resetting its encryption identity or deleting it.
#[derive(Clone, Debug, PartialEq)]
pub enum ApprovalMethod {
    /// Approve on this web page: an OAuth account page or a legacy SSO fallback page.
    Browser(Url),
    /// Enter the account password.
    Password,
}

impl ApprovalMethod {
    /// Returns the way to approve a request that the homeserver answered with the given `info`,
    /// or `None` if Robrix doesn't support any of the ways that it accepts.
    pub fn from_uiaa_info(client: &Client, info: &uiaa::UiaaInfo) -> Option<Self> {
        let has_single_stage = |stage: AuthType| info.flows.iter()
            .any(|flow| flow.stages.len() == 1 && flow.stages[0] == stage);
        if has_single_stage(AuthType::Password) {
            return Some(Self::Password);
        }
        // Legacy SSO accounts approve on the fallback web page, which we then acknowledge.
        let session = info.session.as_ref().filter(|_| has_single_stage(AuthType::Sso))?;
        let mut url = client.homeserver();
        // `pop_if_empty` keeps the path prefix of a homeserver served under one.
        url.path_segments_mut().ok()?
            .pop_if_empty()
            .extend(["_matrix", "client", "v3", "auth", "m.login.sso", "fallback", "web"]);
        url.query_pairs_mut().append_pair("session", session);
        Some(Self::Browser(url))
    }
}

/// Returns the data that approves a request with the given user's password.
pub fn password_auth_data(user_id: &UserId, password: String, session: Option<String>) -> AuthData {
    let mut auth = uiaa::Password::new(
        UserIdentifier::Matrix(MatrixUserIdentifier::new(user_id.to_string())),
        password,
    );
    auth.session = session;
    AuthData::Password(auth)
}

/// An identity reset waiting on the user's approval or password.
struct IdentityReset {
    handle: Arc<IdentityResetHandle>,
    /// Notified to abandon the reset; the SDK's own cancel only stops its polling.
    abandon: Arc<Notify>,
    /// Ready-made auth for the browser-approval stages. The password stage builds its own.
    browser_auth: Option<AuthData>,
}
type IdentityResetSlot = Arc<Mutex<Option<IdentityReset>>>;

/// An action broadcast when the account's list of blocked users changes.
///
/// Contains the new list, sorted by user ID.
#[derive(Clone, Debug)]
pub struct BlockedUsersUpdated(pub Vec<OwnedUserId>);

/// Actions emitted in response to a [`MatrixRequest::OpenOrCreateDirectMessage`].
#[derive(Debug)]
pub enum DirectMessageRoomAction {
    /// A direct message room already existed with the given user.
    FoundExisting {
        user_id: OwnedUserId,
        room_name_id: RoomNameId,
    },
    /// A direct message room didn't exist, and we didn't attempt to create a new one.
    DidNotExist {
        user_profile: UserProfile,
    },
    /// A direct message room didn't exist, but we successfully created a new one.
    NewlyCreated {
        user_profile: UserProfile,
        room_name_id: RoomNameId,
    },
    /// A direct message room didn't exist, and we failed to create a new one.
    FailedToCreate {
        user_profile: UserProfile,
        error: matrix_sdk::Error,
    },
}

/// Either a main room timeline or a thread-focused timeline.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimelineKind {
    MainRoom {
        room_id: OwnedRoomId,
    },
    Thread {
        room_id: OwnedRoomId,
        thread_root_event_id: OwnedEventId,
    },
}
impl TimelineKind {
    /// Returns the thread with the given root, or the room's main timeline without one.
    pub fn new(room_id: OwnedRoomId, thread_root_event_id: Option<OwnedEventId>) -> Self {
        match thread_root_event_id {
            Some(thread_root_event_id) => TimelineKind::Thread { room_id, thread_root_event_id },
            None => TimelineKind::MainRoom { room_id },
        }
    }

    pub fn room_id(&self) -> &OwnedRoomId {
        match self {
            TimelineKind::MainRoom { room_id } => room_id,
            TimelineKind::Thread { room_id, .. } => room_id,
        }
    }

    pub fn thread_root_event_id(&self) -> Option<&OwnedEventId> {
        match self {
            TimelineKind::MainRoom { .. } => None,
            TimelineKind::Thread { thread_root_event_id, .. } => Some(thread_root_event_id),
        }
    }

    /// What to call this timeline in messages shown to the user.
    pub fn desc(&self) -> &'static str {
        match self {
            TimelineKind::MainRoom { .. } => "room",
            TimelineKind::Thread { .. } => "thread",
        }
    }
}
impl std::fmt::Display for TimelineKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TimelineKind::MainRoom { room_id } => write!(f, "MainRoom({})", room_id),
            TimelineKind::Thread { room_id, thread_root_event_id } => {
                write!(f, "Thread({}, {})", room_id, thread_root_event_id)
            }
        }
    }
}

/// The desired response for a [`MatrixRequest::GetRoomPreview`].
#[derive(Clone, Debug)]
pub enum RoomPreviewResponseMode {
    /// Posts a [`RoomPreviewAction::Fetched`] action with the result.
    Action,
    /// Enqueues the result to be inserted into the [`crate::room_preview_cache`],
    /// if successful.
    RoomPreviewCache,
}

/// The set of requests for async work that can be made to the worker thread.
#[allow(clippy::large_enum_variant)]
pub enum MatrixRequest {
    /// Request from the login screen to log in with the given credentials.
    Login(LoginRequest),
    /// Request to logout.
    Logout {
        is_desktop: bool,
    },
    /// Request to delete the user's account, and then log out.
    #[doc(alias("deactivate"))]
    DeleteAccount {
        deletion: AccountDeletion,
        is_desktop: bool,
    },
    /// Request from a new UI to attach to the Matrix core, which starts the session's UI phase
    /// (sync, the rooms list, notifications) or gives this UI its own copies of the UI-facing tasks.
    AttachUi,
    /// Request to run the Reply or Mark as read action that the user picked on a notification.
    NotificationAction {
        action: PendingAction,
        /// Dropping this tells the OS that we're done with this action.
        completion: BackgroundTime,
    },
    /// The user dismissed the given notification.
    NotificationDismissed {
        key: NotificationKey,
        /// Dropping this tells the OS that we're done with this dismissal, which we do once its state is saved.
        completion: BackgroundTime,
    },
    /// Request to finish the notification work that the OS started Robrix for.
    ResumeNotificationWork {
        /// Dropping this tells the OS that we're done with this work.
        completion: BackgroundTime,
    },
    /// Request from a timeline that was just loaded to get its rejected edits,
    /// each via a [`TimelineUpdate::EditRejected`], and the user's votes that haven't been sent yet,
    /// each via a [`TimelineUpdate::PollVote`].
    GetUnsentChanges {
        timeline_kind: TimelineKind,
    },
    /// The user has sent the rejected edit with the given ID again or given up on it, so we don't have to keep it.
    ForgetRejectedEdit {
        transaction_id: OwnedTransactionId,
    },
    /// A request for the pusher manager, e.g. a push that arrived, or a new endpoint from the push service.
    Push(PushRequest),
    /// Request to paginate the older (or newer) events of a room or thread timeline.
    PaginateTimeline {
        timeline_kind: TimelineKind,
        /// The maximum number of timeline events to fetch in each pagination batch.
        num_events: u16,
        direction: PaginationDirection,
    },
    /// The given timeline doesn't show the items of the last [`TimelineUpdate::DroppedItems`] anymore,
    /// so they don't have to be kept up to date.
    ForgetDroppedItems {
        timeline_kind: TimelineKind,
    },
    /// Request to edit the content of an event in the given room's timeline.
    EditMessage {
        timeline_kind: TimelineKind,
        timeline_event_item_id: TimelineEventItemId,
        edit: MessageEdit,
    },
    /// Request to fetch the full details of the given event in the given room's timeline.
    FetchDetailsForEvent {
        timeline_kind: TimelineKind,
        event_id: OwnedEventId,
    },
    /// Request to fetch the latest thread-reply preview and latest reply count
    /// for the given thread root.
    FetchThreadSummaryDetails {
        timeline_kind: TimelineKind,
        thread_root_event_id: OwnedEventId,
        timeline_item_index: usize,
    },
    /// Request to fetch profile information for all members of a room.
    ///
    /// This can be *very* slow depending on the number of members in the room.
    ///
    /// Even though it operates on a room itself, this accepts a `TimelineKind`
    /// in order to be able to send the fetched room member list to a specific timeline UI.
    SyncRoomMemberList {
        timeline_kind: TimelineKind,
    },
    /// Request to create a thread timeline focused on the given thread root event in the given room.
    CreateThreadTimeline {
        room_id: OwnedRoomId,
        thread_root_event_id: OwnedEventId,
    },
    /// Request to stop a thread timeline's backend sync loop (e.g. for when its tab was closed).
    CloseThreadTimeline {
        room_id: OwnedRoomId,
        thread_root_event_id: OwnedEventId,
    },
    /// Request to knock on (request an invite to) the given room.
    Knock {
        room_or_alias_id: OwnedRoomOrAliasId,
        /// The room's name, which our client might not know until we're in the room.
        room_name_id: RoomNameId,
        reason: Option<String>,
        #[doc(alias("via"))]
        server_names: Vec<OwnedServerName>,
    },
    /// Request to invite the given user to the given room.
    InviteUser {
        room_id: OwnedRoomId,
        user_id: OwnedUserId,
    },
    /// Request to join the given room.
    JoinRoom {
        /// The room's name, which our client might not know until we're in the room.
        room_name_id: RoomNameId,
        /// The alias we found the room by, if any. Joining through it doesn't need any `via` servers.
        alias: Option<OwnedRoomAliasId>,
        /// Servers to ask about the room, which are needed if our homeserver isn't in it yet.
        via: Vec<OwnedServerName>,
    },
    /// Request to leave the given room.
    LeaveRoom {
        room_id: OwnedRoomId,
    },
    /// Works out what leaving the given joined room would mean for it,
    /// and then opens a [`JoinLeaveRoomModal`](crate::join_leave_room_modal::JoinLeaveRoomModal) to ask the user about it.
    ConfirmLeavingRoom {
        details: BasicRoomDetails,
    },
    /// Request to get the actual list of members in a room.
    ///
    /// This returns the list of members that can be displayed in the UI.
    ///
    /// Even though it operates on a room itself, this accepts a `TimelineKind`
    /// in order to be able to send the fetched room member list to a specific timeline UI.
    GetRoomMembers {
        timeline_kind: TimelineKind,
        memberships: RoomMemberships,
        /// * If `true`, only the local cache will be accessed.
        /// * If `false`, the local members are sent first, and then if some might've been missing,
        ///   all members are fetched from the server and sent again.
        local_only: bool,
    },
    /// Request to get the members to list in a popped-out room members pane,
    /// which has no timeline to get them via [`MatrixRequest::GetRoomMembers`].
    ///
    /// The result is posted as a [`RoomMembersFetchAction`].
    GetRoomMembersList {
        room_id: OwnedRoomId,
        /// See [`MatrixRequest::GetRoomMembers::local_only`].
        local_only: bool,
    },
    /// Request to fetch the preview (basic info) for the given room,
    /// either one that is joined locally or one that is unknown.
    ///
    /// On completion, the result is dispatched according to `response_mode`:
    /// either as a [`RoomPreviewAction::Fetched`] action, or by enqueueing
    /// a cache update into the [`crate::room_preview_cache`].
    GetRoomPreview {
        room_or_alias_id: OwnedRoomOrAliasId,
        via: Vec<OwnedServerName>,
        response_mode: RoomPreviewResponseMode,
    },
    /// Request to find out which screen should show a clicked link's room, space, or event.
    /// Emits a [`RoomLinkResolved`] action with the result.
    ResolveRoomLink {
        link: RoomLink,
        /// The ID of the link's room, if the UI already knows it (e.g., from its alias).
        known_room_id: Option<OwnedRoomId>,
    },
    /// Request to load the given room if it's outdated, i.e., replaced by a newer room that we've joined.
    ///
    /// This posts `AppStateAction::RoomLoadedSuccessfully` once it's loaded, or else an [`OutdatedRoomNotLoaded`] action.
    /// For a joined or invited room that the rooms list just hasn't loaded yet, the rooms list posts the former once it does.
    LoadOutdatedRoom {
        room_id: OwnedRoomId,
    },
    /// Request to get the current user's membership in the given room, which can be any room at all.
    ///
    /// The result is sent to the [room membership cache](crate::room::membership).
    GetRoomMembership {
        room_id: OwnedRoomId,
    },
    /// Request to fetch the full details (the room preview) of a tombstoned room.
    GetSuccessorRoomDetails {
        tombstoned_room_id: OwnedRoomId,
    },
    /// Request to create or open a direct message room with the given user.
    ///
    /// If there is no existing DM room with the given user, this will create a new DM room
    /// if `allow_create` is `true`; otherwise it will emit an action indicating that
    /// no DM room existed, upon which the UI will prompt the user to confirm that they want
    /// to proceed with creating a new DM room.
    #[doc(alias("dm"))]
    OpenOrCreateDirectMessage {
        user_profile: UserProfile,
        allow_create: bool,
    },
    /// Request to create a new room with the given details, and then invite people to it.
    ///
    /// The result is posted as a [`CreateRoomAction`](crate::home::create_room_modal::CreateRoomAction).
    CreateRoom {
        details: NewRoomDetails,
    },
    /// Request to fetch the room versions that our homeserver supports,
    /// which are posted as a [`CreateRoomAction::RoomVersions`](crate::home::create_room_modal::CreateRoomAction::RoomVersions).
    GetRoomVersions,
    /// Request to fetch profile information for the given user ID.
    GetUserProfile {
        user_id: OwnedUserId,
        /// * If `Some`, the user is known to be a member of a room, so this will
        ///   fetch the user's profile from that room's membership info.
        /// * If `None`, the user's profile info will be fetched from the server
        ///   in a room-agnostic manner, and no room membership info will be returned.
        room_id: Option<OwnedRoomId>,
        /// * If `true` (not recommended), only the local cache will be accessed.
        /// * If `false` (recommended), details will be fetched from the server.
        local_only: bool,
    },
    /// Request to fetch the number of unread messages in the given room.
    GetNumberUnreadMessages {
        timeline_kind: TimelineKind,
    },
    /// Request to set the unread flag for the given room.
    SetUnreadFlag {
        room_id: OwnedRoomId,
        /// If `true`, marks the room as unread.
        /// If `false`, marks the room as read.
        mark_as_unread: bool,
    },
    /// Request to mark the given room as fully read.
    ///
    /// This sends a read receipt for the latest-seen event,
    /// moves the fully-read marker to right after that event,
    /// and clears the unread flag for the given room.
    /// That receipt covers older thread replies too, and each thread with newer replies gets its own.
    MarkRoomAsRead {
        room_id: OwnedRoomId,
    },
    /// Request to set the favorite flag for the given room.
    SetIsFavorite {
        room_id: OwnedRoomId,
        is_favorite: bool,
    },
    /// Request to set the low priority flag for the given room.
    SetIsLowPriority {
        room_id: OwnedRoomId,
        is_low_priority: bool,
    },
    /// Request to set the notification mode of the given room,
    /// which is then posted to the widgets subscribed to [`RoomDataKind::RoomInfo`].
    SetRoomNotificationMode {
        room_id: OwnedRoomId,
        /// The new mode, or `None` to use the default mode.
        mode: Option<RoomNotificationMode>,
    },
    /// Request to fetch the account's notification rules, which are posted to the notification settings.
    GetAccountNotificationRules,
    /// Request to make the given change to the account's notification rules, which are then posted to the notification settings.
    ChangeAccountNotificationRules {
        change: AccountNotificationRulesChange,
    },
    /// Request to gather diagnostic info about the given room's sync/cache state.
    GetRoomDiagnostics {
        room_id: OwnedRoomId,
    },
    /// Request to clear the event cache of all rooms, forcing a re-fetch from the homeserver.
    ClearEventCache,
    /// Request to generate a Matrix link (permalink) for a room or event.
    GenerateMatrixLink {
        /// The ID of the room to generate a link for.
        room_id: OwnedRoomId,
        /// * If `Some`, the link will point to this specific event within the room.
        /// * If `None`, the link will point to the room itself.
        event_id: Option<OwnedEventId>,
        /// * If `true`, the `matrix:` URI scheme will be used to create a [`MatrixUri`](matrix_sdk::ruma::MatrixUri).
        /// * If `false` (default), the `https://matrix.to` scheme will be used to create a [`MatrixToUri`](matrix_sdk::ruma::MatrixToUri).
        use_matrix_scheme: bool,
        /// * If `true` (default is false), the link will include an action hint to join the room.
        join_on_click: bool,
        /// * If `true`, the link will be copied to the clipboard.
        /// * If `false`, the link will replace plain links to this room in a `MentionableTextInput`.
        copy_to_clipboard: bool,
    },
    /// Request to block or unblock a user.
    #[doc(alias("ignore", "unignore"))]
    BlockUser {
        user_id: OwnedUserId,
        /// Whether to block (`true`) or unblock (`false`) the user.
        block: bool,
    },
    /// Request to set or remove the avatar of the current user's account.
    SetAvatar {
        /// * If `Some`, the avatar will be set to the given MXC URI.
        /// * If `None`, the avatar will be removed.
        avatar_url: Option<OwnedMxcUri>,
    },
    /// Request to upload the given image file and set it as the current user's avatar.
    ///
    /// The result is delivered as either an [`AccountDataAction::AvatarChanged`] or
    /// [`AccountDataAction::AvatarChangeFailed`] action.
    UploadAvatar {
        file_data: FileUploadMetadata,
    },
    /// Request to set or remove the display name of the current user's account.
    SetDisplayName {
        /// * If `Some`, the display name will be set to the given value.
        /// * If `None`, the display name will be removed.
        new_display_name: Option<String>,
    },
    /// Request to fetch our own [`Device`].
    /// The response is delivered via [`AccountDataAction::OwnDeviceFetched`].
    GetOwnDevice,
    /// Request to fetch the URL of the homeserver's account management page.
    /// The response is delivered via [`AccountDataAction::AccountManagementUrlFetched`].
    GetAccountManagementUrl,
    /// Request to fetch the URL of the homeserver's web page for deleting an account.
    /// The response is delivered via [`DeleteAccountModalAction::UrlFetched`].
    GetAccountDeletionUrl,
    /// Request to verify this device by sending an outgoing verification request
    /// to the user's other logged-in devices, which'll open the verification modal.
    RequestSelfVerification,
    /// Request to verify another user by sending them a verification request
    /// in our DM room with them, which'll open the verification modal.
    RequestUserVerification {
        user_id: OwnedUserId,
    },
    /// Request to find out whether we've verified the given user.
    /// The response is delivered to the [`crate::profile::user_verification_cache`].
    GetUserVerificationState {
        user_id: OwnedUserId,
    },
    /// Request to fetch the devices (sessions) that the given user is logged in on.
    /// The response is sent to the UI as a [`crate::profile::user_devices::UserDevicesAction`].
    GetUserDevices {
        user_id: OwnedUserId,
        /// Whether to first ask the homeserver for this user's latest devices,
        /// which we only do if the SDK doesn't already keep their devices up to date.
        /// The SDK only does so for ourselves and the users that we share an encrypted room with.
        query_server: bool,
    },
    /// Request to accept that the given user reset their identity, which stops the warnings about it.
    /// If we had verified them before, this also withdraws that verification.
    AcknowledgeIdentityReset {
        user_id: OwnedUserId,
    },
    /// Request to fetch an Avatar image from the server.
    /// Upon completion of the async media request, the `on_fetched` function
    /// will be invoked with the content of an `AvatarUpdate`.
    FetchAvatar {
        mxc_uri: OwnedMxcUri,
        on_fetched: fn(AvatarUpdate),
    },
    /// Request to fetch media from the server.
    /// Upon completion of the async media request, the `on_fetched` function
    /// will be invoked with four arguments: the `destination`, the `media_request`,
    /// the result of the media fetch, and the `update_sender`.
    FetchMedia {
        media_request: MediaRequestParameters,
        on_fetched: OnMediaFetchedFn,
        destination: MediaCacheEntryRef,
        update_sender: Option<crossbeam_channel::Sender<TimelineUpdate>>,
    },
    /// Request to send a message to the given room.
    SendMessage {
        timeline_kind: TimelineKind,
        message: MessageToSend,
        replied_to: Option<Reply>,
        #[cfg(feature = "tsp")]
        sign_with_tsp: bool,
    },
    /// Request to send a file attachment to the given room.
    SendAttachment {
        upload_id: FileUploadAttemptId,
        upload: AttachmentUpload,
    },
    /// Sends a notice to the given room that the current user is or is not typing.
    ///
    /// This request does not return a response or notify the UI thread, and
    /// furthermore, there is no need to send a follow-up request to stop typing
    /// (though you certainly can do so).
    SendTypingNotice {
        room_id: OwnedRoomId,
        typing: bool,
    },
    /// Ask the homeserver which login methods it supports.
    ///
    /// A response is provided via [LoginAction::LoginMethods`].
    QueryLoginMethods {
        homeserver: String,
    },
    /// Log in through the homeserver's own sign-in page, which opens in a browser.
    LoginViaBrowser {
        homeserver: String,
        kind: BrowserLoginKind,
    },
    /// Cancel an in-flight `LoginViaBrowser` request.
    CancelBrowserLogin,
    /// A URL that the OS opened in Robrix, with which the browser passes a login back to Robrix.
    BrowserLoginRedirect {
        url: String,
    },
    /// Replies with the current `RecoveryAction::StateChanged`.
    GetRecoveryState,
    /// Set up secret storage and key backup, replying with the new recovery key.
    EnableRecovery,
    /// Rotate the recovery key, replying with the new one.
    ResetRecoveryKey,
    /// Import this account's secrets from secret storage using the given recovery key,
    /// which verifies this device and gives it access to the key backup.
    RecoverWithKey {
        recovery_key: String,
    },
    /// Start resetting the encryption identity (cross-signing keys, backup, and recovery).
    ResetIdentity,
    /// Finish an identity reset once the homeserver's approval stage can be satisfied.
    /// The password stage needs `password`; the browser stages poll until approved.
    ContinueIdentityReset {
        password: Option<String>,
    },
    /// Give up on the in-flight identity reset, leaving it to be run again later if desired.
    AbandonIdentityReset,
    /// Subscribe to typing notices for the given room.
    ///
    /// This is only valid for the main room timeline, not for thread-focused timelines.
    ///
    /// This request does not immediately return a response or notify the UI thread,
    /// but it will send updates to the UI via the timeline's update sender.
    SubscribeToTypingNotices {
        room_id: OwnedRoomId,
        /// Whether to subscribe or unsubscribe.
        subscribe: bool,
    },
    /// Subscribe to changes in the read receipts of our own user.
    ///
    /// This is only valid for the main room timeline, not for thread-focused timelines.
    /// Updates are sent to the UI via the timeline's update sender.
    SubscribeToOwnUserReadReceiptsChanged {
        room_id: OwnedRoomId,
        /// Whether to subscribe or unsubscribe.
        subscribe: bool,
    },
    /// Subscribe to changes in the set of pinned events (their IDs only) in the given timeline's room,
    /// which are sent to the UI via that timeline's update sender.
    SubscribeToPinnedEventIds {
        timeline_kind: TimelineKind,
        /// Whether to subscribe or unsubscribe.
        subscribe: bool,
    },
    /// Move the given room's read marker to the given event after the user left the room,
    /// unless they've marked the room as unread meanwhile, since they want to come back to where they were.
    MoveReadMarkerAfterLeaving {
        room_id: OwnedRoomId,
        event_id: OwnedEventId,
    },
    /// Stop counting the mentions in the given messages as unread, including the ones that edits added to them,
    /// since the user has seen them, even though no read receipt covers those edits
    /// (see [`crate::unreads_sync::UnreadMention::is_added_by_edit`]).
    MarkMentionsAsSeen {
        room_id: OwnedRoomId,
        event_ids: Vec<OwnedEventId>,
    },
    /// Subscribe to what the user hasn't read yet in the given timeline,
    /// which is sent to the UI via that timeline's update sender.
    SubscribeToUnreads {
        timeline_kind: TimelineKind,
        /// Whether to subscribe or unsubscribe.
        subscribe: bool,
    },
    /// Subscribe to the identity resets of the given room's members,
    /// which are sent to the UI via the room's main timeline update sender.
    SubscribeToIdentityResets {
        room_id: OwnedRoomId,
        /// Whether to subscribe or unsubscribe.
        subscribe: bool,
    },
    /// Subscribe to the given `kind` of data feed from the given room, e.g., pinned messages, threads.
    ///
    /// The data is posted upon several conditions:
    /// * immediately (if available), or once its first page loads,
    /// * whenever the data changes,
    /// * upon every new subscriber.
    SubscribeToRoomData {
        room_id: OwnedRoomId,
        kind: RoomDataKind,
        /// A unique ID for this subscription, which a list holds while it shows this data
        /// (or keeps in its saved state, so the data isn't reloaded when it's shown again).
        subscriber: WidgetUid,
        /// Whether to subscribe or unsubscribe.
        subscribe: bool,
    },
    /// Loads the next page of the given room's threads, which are then posted
    /// to the widgets subscribed to them via [`RoomDataKind::Threads`].
    PaginateThreadsList {
        room_id: OwnedRoomId,
    },
    /// Sends a read receipt for the given event to the given room or thread timeline.
    ReadReceipt {
        timeline_kind: TimelineKind,
        event_id: OwnedEventId,
        receipt_type: ReceiptType,
    },
    /// Requests the event ID of the given user's latest read receipt in this timeline.
    ///
    /// The response is delivered back to the main UI thread via [`TimelineUpdate::UserReadReceiptFetched`].
    GetUserReadReceipt {
        timeline_kind: TimelineKind,
        user_id: OwnedUserId,
    },
    /// Sends a request to obtain the current user's power levels in this room or space.
    ///
    /// The response is delivered back to the main UI thread via a [`UserPowerLevelsUpdated`] action,
    /// and also via [`TimelineUpdate::UserPowerLevels`] to each of this room's timelines.
    GetRoomPowerLevels {
        room_id: OwnedRoomId,
    },
    /// Reads the current user's power levels in many rooms, a few rooms at a time (or one at a time in the background),
    /// and then sends all of them to the rooms list in one [`RoomsListUpdate::UpdatePowerLevels`].
    GetPowerLevelsInRooms {
        room_ids: Vec<OwnedRoomId>,
        in_background: bool,
    },
    /// Toggles the given reaction to the given event in the given room.
    ToggleReaction {
        timeline_kind: TimelineKind,
        timeline_event_id: TimelineEventItemId,
        reaction: String,
    },
    /// Sends the given new poll to the given room or thread.
    SendPoll {
        timeline_kind: TimelineKind,
        poll: NewUnstablePollStartEventContent,
    },
    /// Edits the given poll, unless it has ended, or `only_if_no_other_votes` and other people have voted in it,
    /// and says whether it did with a [`PollEditorModalAction::EditResult`].
    EditPoll {
        timeline_kind: TimelineKind,
        timeline_event_item_id: TimelineEventItemId,
        fallback_text: String,
        poll: UnstablePollStartContentBlock,
        /// Whether to edit the poll only if nobody else has voted in it, because the edit would clear
        /// or change the meaning of other people's votes, and the user wasn't asked to confirm that,
        /// since nobody else had voted when the poll editor opened.
        only_if_no_other_votes: bool,
    },
    /// Votes in the given poll, which replaces the user's earlier vote, even without a connection.
    ///
    /// No answers takes back the user's vote. We tell every timeline of the poll's room
    /// how the vote is going (see `TimelineUpdate::PollVote`).
    RespondToPoll {
        room_id: OwnedRoomId,
        poll_start_event_id: OwnedEventId,
        vote: ChosenPollVote,
    },
    /// Ends the given poll, after which nobody can vote in it and its results are final.
    EndPoll {
        timeline_kind: TimelineKind,
        poll_start_event_id: OwnedEventId,
    },
    /// Request to add the given emoji to the front of the account's recently used emoji.
    ///
    /// The updated list arrives via a [`RecentEmojisAction::Updated`](crate::shared::recent_emojis::RecentEmojisAction)
    /// action once the homeserver syncs it back to us, or a `RecentEmojisAction::PickNotSaved` if adding it failed.
    AddRecentEmoji {
        emoji: String,
    },
    /// Request to save the given changes to the account's `m.media_preview_config`,
    /// which must include all earlier changes that haven't been saved yet.
    ///
    /// The result arrives via a `Saved` or `NotSaved`
    /// [`MediaPreviewConfigAction`](crate::settings::media_preview_config::MediaPreviewConfigAction).
    SaveMediaPreviewConfig {
        changes: MediaPreviewConfigEventContent,
    },
    /// Redacts (deletes) the given event in the given room.
    #[doc(alias("delete"))]
    RedactMessage {
        timeline_kind: TimelineKind,
        timeline_event_id: TimelineEventItemId,
        reason: Option<String>,
    },
    /// Reports the given message, room, or user to the homeserver's admins.
    ///
    /// The result is shown to the user as a popup notification.
    Report {
        target: ReportTarget,
        reason: Option<String>,
    },
    /// Kicks, bans, unbans, mutes, or unmutes a member of a room.
    ///
    /// The result is shown to the user as a popup notification.
    #[doc(alias("kick", "ban", "unban", "mute", "unmute"))]
    ModerateMember {
        moderation: MemberModeration,
        reason: Option<String>,
    },
    /// Requests what the current user can do to the given user in the given room.
    ///
    /// The result is posted as a [`MemberAbilitiesFetched`](moderation::MemberAbilitiesFetched) action.
    GetMemberAbilities {
        room_id: OwnedRoomId,
        user_id: OwnedUserId,
    },
    /// Requests when a user joined the given room, going back from their latest member event in it.
    ///
    /// The result is posted as a [`UserJoinDateFetched`](user_join_date::UserJoinDateFetched) action.
    GetUserJoinDate {
        room_id: OwnedRoomId,
        member_event: SyncRoomMemberEvent,
    },
    /// Requests all of the given user's messages that we can see in the given room.
    ///
    /// See [`moderation::fetch_user_messages()`].
    GetUserMessages {
        room_id: OwnedRoomId,
        user_id: OwnedUserId,
        fetch_id: u64,
        stop: oneshot::Receiver<()>,
    },
    /// Requests the edit history of the given message: its original content and each edit of it.
    ///
    /// See [`edit_history_modal::fetch_edit_history()`](crate::home::edit_history_modal::fetch_edit_history).
    GetEditHistory {
        room_id: OwnedRoomId,
        event_id: OwnedEventId,
        fetch_id: u64,
    },
    /// Removes the given messages from the given room.
    ///
    /// See [`moderation::remove_user_messages()`].
    RemoveUserMessages {
        room_id: OwnedRoomId,
        messages: Vec<UserMessage>,
        reason: Option<String>,
        stop: oneshot::Receiver<()>,
    },
    /// Retries sending the given local echo of a message,
    /// typically one that previously failed to send.
    RetrySend {
        timeline_kind: TimelineKind,
        timeline_event_id: TimelineEventItemId,
    },
    /// Pin or unpin the given event in the given room, even without a connection.
    ///
    /// The result is shown to the user as a popup notification.
    #[doc(alias("unpin"))]
    PinEvent {
        room_id: OwnedRoomId,
        event_id: OwnedEventId,
        pin: bool,
    },
    /// Unpin all of the pinned events in the given room, even without a connection.
    ///
    /// The result is shown to the user as a popup notification.
    UnpinAllEvents {
        room_id: OwnedRoomId,
    },
    /// Request to fetch URL preview from the Matrix homeserver.
    GetUrlPreview {
        url: String,
        on_fetched: OnLinkPreviewFetchedFn,
        destination: Arc<Mutex<crate::home::link_preview::TimestampedCacheEntry>>,
        update_sender: Option<crossbeam_channel::Sender<TimelineUpdate>>,
    },
    /// Request to download a media attachment/file.
    ///
    /// The given callback `on_download_result` is called from the backend
    /// matrix worker tokio task.
    /// If the given McxUri was already downloading, the request is rejected
    /// and `on_download_result` is called with `Cancelled`.
    DownloadMedia {
        media_source: MediaSource,
        filename: String,
        on_download_result: Box<dyn FnOnce(MediaDownloadResult) + Send + 'static>,
    },
    /// Request to cancel an in-progress download.
    CancelDownload(OwnedMxcUri),
    /// Request to find all known rooms and spaces that match the `query` string.
    /// 
    /// Returns a list of matching rooms/spaces via [`MentionMatches`]
    GetMatchingRooms {
        query: String,
        request_id: u64,
        owner: WidgetUid,
    },
    /// Request to look up the rooms and spaces that the `query` text could exactly be, e.g., a partial alias.
    ///
    /// The results are posted as a [`DirectorySearchAction::ExactRooms`](crate::directory_search::DirectorySearchAction::ExactRooms).
    ResolveRoomSearchQuery {
        query: String,
    },
    /// Request to look up the users that the `query` text could exactly be, e.g., a partial user ID.
    ///
    /// The results are posted as a [`DirectorySearchAction::ExactUsers`](crate::directory_search::DirectorySearchAction::ExactUsers).
    ResolveUserSearchQuery {
        query: String,
    },
    /// Request to search the room directory of the given `server` (or our own homeserver's if `None`)
    /// for rooms or spaces matching the `query` text.
    ///
    /// If `next_batch` is `Some`, this gets that next page of matches.
    /// The results are posted as a [`DirectorySearchAction::DirectoryRooms`](crate::directory_search::DirectorySearchAction::DirectoryRooms).
    SearchRoomDirectory {
        query: String,
        kind: crate::directory_search::RoomKind,
        server: Option<OwnedServerName>,
        next_batch: Option<String>,
    },
    /// Request to search our homeserver's user directory for the `query` text, getting up to `limit` users.
    ///
    /// The results are posted as a [`DirectorySearchAction::DirectoryUsers`](crate::directory_search::DirectorySearchAction::DirectoryUsers).
    SearchUserDirectory {
        query: String,
        limit: u32,
    },
}

/// A message that [`MatrixRequest::SendMessage`] sends.
#[derive(Clone, Debug)]
pub enum MessageToSend {
    /// A message that the user entered in the message input.
    Entered(NewMessage),
    /// The user's location, as a `geo:` URI.
    Location(String),
}

impl MessageToSend {
    /// Builds the content to send for this message.
    ///
    /// This can parse Markdown or HTML, so don't call it on the UI thread.
    fn to_content(&self) -> RoomMessageEventContent {
        match self {
            Self::Entered(message) => message.to_content(),
            Self::Location(geo_uri) => RoomMessageEventContent::new(MessageType::Location(
                LocationMessageEventContent::new(geo_uri.clone(), geo_uri.clone())
            )),
        }
    }
}

/// Submits a request to the worker thread to be executed asynchronously.
pub fn submit_async_request(req: MatrixRequest) {
    if let Some(sender) = REQUEST_SENDER.lock().unwrap().as_ref() {
        sender.send(req)
            .expect("BUG: matrix worker task receiver has died!");
    }
}

/// A media download in flight, tracked by MXC so duplicates are rejected and
/// the fetch can be cancelled.
struct ActiveDownload {
    /// Aborts the underlying fetch when [`MatrixRequest::CancelDownload`] arrives.
    abort_handle: futures_util::future::AbortHandle,
    /// Delivers the result to the requester. Whichever of the completion or
    /// cancellation path runs removes it from the map and calls it.
    on_download_result: Box<dyn FnOnce(MediaDownloadResult) + Send + 'static>,
}

/// Spawns a one-off async task on the backend Tokio runtime.
pub fn spawn_async_task<F>(future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    get_or_create_tokio_runtime().spawn(future);
}

/// Details of a login request that get submitted within [`MatrixRequest::Login`].
pub enum LoginRequest{
    LoginByPassword(LoginByPassword),
    /// A browser-based login (OAuth 2.0 or legacy SSO) finished on this already-logged-in client.
    BrowserLoginSuccess(Client, ClientSessionPersisted),
    LoginByCli,
}

/// Which kind of browser-based login to perform.
#[derive(Clone, Copy, Debug)]
pub enum BrowserLoginKind {
    /// Login using the newer OAuth 2.0 API.
    OAuth {
        /// If true, this asks the server to open its sign-up page.
        create_account: bool,
    },
    /// The legacy `m.login.sso` flow.
    #[doc(alias("single sign-on"))]
    LegacySso,
}

/// The various methods that a user can log in to a given homeserver.
#[derive(Clone, Debug, Default)]
pub struct LoginMethods {
    /// Whether the homeserver offers an OAuth 2.0 API, so users can log in on its website.
    pub has_oauth: bool,
    /// Whether the OAuth 2.0 sign-in page can also create a new account.
    pub supports_create_account: bool,
    /// Whether the homeserver offers a password-based login flow.
    pub has_password: bool,
    /// The legacy `m.login.sso` flow, which is only used for homeservers without OAuth 2.0.
    pub has_sso: bool,
}
/// Info needed to log in to a Matrix homeserver via username and password.
pub struct LoginByPassword {
    pub user_id: String,
    pub password: String,
    pub homeserver: Option<String>,
}


/// The entry point for the worker task that runs Matrix-related operations.
///
/// All this task does is wait for [`MatrixRequests`] from the main UI thread
/// and then executes them within an async runtime context.
async fn matrix_worker_task(
    mut request_receiver: UnboundedReceiver<MatrixRequest>,
    login_sender: Sender<LoginRequest>,
    ui_generation: watch::Sender<u64>,
    executor: ExecutorSender,
    identity_reset: IdentityResetSlot,
    e2ee_ready: watch::Receiver<bool>,
    session_state: watch::Receiver<SessionState>,
    push_requests: UnboundedSender<PushRequest>,
) -> Result<()> {
    log!("Started matrix_worker_task.");

    // The async tasks that are spawned to subscribe to changes in our own user's read receipts for each room.
    let mut subscribers_own_user_read_receipts: HashMap<OwnedRoomId, JoinHandle<()>> = HashMap::new();
    // The async tasks that are spawned to subscribe to changes in the pinned events for each room or thread timeline.
    let mut subscribers_pinned_events: HashMap<TimelineKind, JoinHandle<()>> = HashMap::new();
    // The async tasks that are spawned to subscribe to what's unread in each room or thread timeline.
    let mut subscribers_unreads: HashMap<TimelineKind, JoinHandle<()>> = HashMap::new();
    // Notifying this cancels the browser login currently in flight.
    let mut browser_login_cancel: Option<Arc<Notify>> = None;
    // Passes the redirect URLs that the OS opens in Robrix to the browser login currently in flight.
    let mut browser_login_redirects: Option<UnboundedSender<String>> = None;
    // The async tasks spawned to handle media downloads, keyed by MxcUri.
    // Here we intentionally use a `std` Mutex, not async, since it's cheaper under no contention.
    let download_tasks: Arc<Mutex<HashMap<OwnedMxcUri, ActiveDownload>>> = Arc::new(Mutex::new(HashMap::new()));
    let recent_emoji_writer = spawn_recent_emoji_writer();
    let media_preview_config_writer = spawn_media_preview_config_writer();
    let account_notification_rules_requests = spawn_account_notification_rules_handler(session_state);

    while let Some(request) = request_receiver.recv().await {
        match request {
            MatrixRequest::Login(login_request) => {
                if let Err(e) = login_sender.send(login_request).await {
                    error!("Error sending login request to login_sender: {e:?}");
                    Cx::post_action(LoginAction::LoginFailure(String::from(
                        "BUG: failed to send login request to login worker task."
                    )));
                }
            }

            MatrixRequest::Logout { is_desktop } => {
                log!("Received MatrixRequest::Logout, is_desktop: {}", is_desktop);
                let _logout_task = Handle::current().spawn(async move {
                    log!("Starting logout task");
                    // Use the state machine implementation
                    match logout_with_state_machine(is_desktop).await {
                        Ok(()) => {
                            log!("Logout completed successfully via state machine");
                        },
                        Err(e) => {
                            error!("Logout failed: {e:?}");
                        }
                    }
                });
            }

            MatrixRequest::DeleteAccount { deletion, is_desktop } => {
                Handle::current().spawn(async move {
                    if let Err(e) = delete_account_with_state_machine(deletion, is_desktop).await {
                        error!("Failed to delete the account: {e:?}");
                    }
                });
            }

            MatrixRequest::AttachUi => ui_generation.send_modify(|generation| *generation += 1),

            MatrixRequest::NotificationAction { action, completion } => {
                let _ = executor.send(ExecutorRequest::Submit { action, completion });
            }

            MatrixRequest::NotificationDismissed { key, completion } => {
                let _ = executor.send(ExecutorRequest::Dismissed { key, completion });
            }

            MatrixRequest::ResumeNotificationWork { completion } => {
                let _ = executor.send(ExecutorRequest::Replay { completion: Some(completion) });
            }

            MatrixRequest::GetUnsentChanges { timeline_kind } => {
                let _ = executor.send(ExecutorRequest::GetUnsentChanges { timeline_kind });
            }

            MatrixRequest::ForgetRejectedEdit { transaction_id } => {
                let _ = executor.send(ExecutorRequest::ForgetRejectedEdit { transaction_id });
            }

            MatrixRequest::Push(request) => {
                let _ = push_requests.send(request);
            }

            MatrixRequest::PaginateTimeline {timeline_kind, num_events, direction} => {
                let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                let Some(details) = get_per_timeline_details(&mut all_joined_rooms, &timeline_kind) else {
                    log!("Skipping pagination request for unknown {timeline_kind}");
                    continue;
                };
                details.ensure_subscriber_started();
                details.timeline_request_sender.send_modify(|request| {
                    enqueue_pagination(&mut request.pending_pagination, TimelinePaginationRequest {
                        num_events,
                        direction,
                    });
                });
            }

            MatrixRequest::ForgetDroppedItems { timeline_kind } => {
                let Some(timeline) = get_timeline(&timeline_kind) else { continue };
                let _forget_task = Handle::current().spawn(async move { timeline.forget_dropped_items().await });
            }

            MatrixRequest::EditMessage { timeline_kind, timeline_event_item_id, edit } => {
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for edit request");
                    // The editing pane still has the user's text, so they just need to know it wasn't sent.
                    enqueue_popup_notification("Couldn't send your edit: this room isn't available right now.", PopupKind::Error, None);
                    continue;
                };

                // Spawn a new async task that will make the actual edit request.
                let _edit_task = Handle::current().spawn(async move {
                    log!("Sending request to edit message {timeline_event_item_id:?} in {timeline_kind}...");
                    // Building the edit parses Markdown, so we do it here rather than on the UI thread.
                    let result = edit_message(&timeline, &timeline_event_item_id, edit.into_content()).await;
                    match result {
                        Ok(_) => {
                            log!("Successfully edited message {timeline_event_item_id:?} in {timeline_kind}.");
                            // Re-enable the send queue after editing a message, since a prior failure
                            // may have disabled the room's send queue.
                            if matches!(timeline_event_item_id, TimelineEventItemId::TransactionId(_)) {
                                timeline.room().send_queue().set_enabled(true);
                            }
                        }
                        Err(ref e) => error!("Error editing message {timeline_event_item_id:?} in {timeline_kind}: {e:?}"),
                    }
                    if sender.send(TimelineUpdate::MessageEdited {
                        timeline_event_item_id,
                        result,
                    }).is_err() {
                        error!("Failed to send edit result to UI for {timeline_kind}");
                    }
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::FetchDetailsForEvent { timeline_kind, event_id } => {
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for fetch details for event request");
                    continue;
                };

                let _fetch_task = Handle::current().spawn(async move {
                    // log!("Sending request to fetch details for event {event_id} in {timeline_kind}...");
                    let result = timeline.fetch_details_for_event(&event_id).await;
                    match &result {
                        Ok(_) => {
                            // log!("Successfully fetched details for event {event_id} in {timeline_kind}.");
                        }
                        Err(_e) => {
                            // error!("Error fetching details for event {event_id} in {timeline_kind}: {_e:?}");
                        }
                    }
                    if sender.send(TimelineUpdate::EventDetailsFetched { event_id, result }).is_err() {
                        error!("Failed to send fetched event details to UI for {timeline_kind}");
                    }
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::FetchThreadSummaryDetails {
                timeline_kind,
                thread_root_event_id,
                timeline_item_index,
            } => {
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for fetch thread summary details request");
                    continue;
                };

                let _fetch_task = Handle::current().spawn(async move {
                    let room = timeline.room();
                    // The server's copy of the root bundles the thread's current reply count and latest reply.
                    let (num_replies, latest_reply_event) = match room.event(&thread_root_event_id, None).await {
                        Ok(root) => match get_bundled_thread_summary(room, &root).await {
                            Some((num_replies, latest_reply)) => (Some(num_replies), latest_reply),
                            None => (Some(0), None),
                        },
                        Err(_) => (None, None),
                    };
                    let latest_reply_preview_text = match latest_reply_event.as_ref() {
                        Some(event) => text_preview_of_latest_thread_reply(room, event).await,
                        None => None,
                    };

                    if sender.send(TimelineUpdate::ThreadSummaryDetailsFetched {
                        thread_root_event_id,
                        timeline_item_index,
                        num_replies,
                        latest_reply_preview_text,
                    }).is_err() {
                        error!("Failed to send fetched thread summary details to UI for {timeline_kind}");
                    }
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::SyncRoomMemberList { timeline_kind } => {
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for sync members list request");
                    continue;
                };

                let _fetch_task = Handle::current().spawn(async move {
                    log!("Sending sync room members request for {timeline_kind}...");
                    timeline.fetch_members().await;
                    log!("Completed sync room members request for {timeline_kind}.");
                    if sender.send(TimelineUpdate::RoomMembersSynced).is_err() {
                        error!("Failed to send synced room members to UI for {timeline_kind}");
                    }
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::CreateThreadTimeline { room_id, thread_root_event_id } => {
                let main_room_timeline = {
                    let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                    let Some(room_info) = all_joined_rooms.get_mut(&room_id) else {
                        error!("BUG: room info not found for create thread timeline request, room {room_id}");
                        continue;
                    };
                    if room_info.thread_timelines.contains_key(&thread_root_event_id) {
                        continue;
                    }
                    let newly_pending = room_info.pending_thread_timelines.insert(thread_root_event_id.clone());
                    if !newly_pending {
                        continue;
                    }
                    room_info.main_timeline.timeline.clone()
                };

                let _create_thread_timeline_task = Handle::current().spawn(async move {
                    log!("Creating thread-focused timeline for room {room_id}, thread {thread_root_event_id}...");
                    let build_result = main_room_timeline.room()
                        .timeline_builder()
                        .with_focus(TimelineFocus::Thread {
                            thread_id: thread_root_event_id.clone(),
                        })
                        .track_read_marker_and_receipts(TimelineReadReceiptTracking::AllEvents)
                        .build()
                        .await;

                    match build_result {
                        Ok(thread_timeline) => {
                            let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                            let Some(room_info) = all_joined_rooms.get_mut(&room_id) else {
                                return;
                            };
                            if !room_info.pending_thread_timelines.remove(&thread_root_event_id) {
                                log!("Thread-focused timeline for room {room_id}, thread {thread_root_event_id} was closed during creation; discarding it.");
                                return;
                            }
                            log!("Successfully created thread-focused timeline for room {room_id}, thread {thread_root_event_id}.");
                            let thread_timeline = Arc::new(thread_timeline);
                            let (timeline_update_sender, timeline_update_receiver) = crossbeam_channel::unbounded();
                            let (request_sender, request_receiver) = watch::channel(TimelineRequest {
                                backwards_paginate: Vec::new(),
                                is_timeline_open: true,
                                pending_pagination: Vec::new(),
                            });
                            let timeline_subscriber_handler_task = Handle::current().spawn(
                                timeline_subscriber_handler(
                                    thread_timeline.clone(),
                                    timeline_update_sender.clone(),
                                    request_sender.clone(),
                                    request_receiver,
                                    Some(thread_root_event_id.clone()),
                                )
                            );
                            room_info.thread_timelines.insert(
                                thread_root_event_id.clone(),
                                PerTimelineDetails {
                                    timeline: thread_timeline,
                                    timeline_update_sender,
                                    timeline_request_sender: request_sender.clone(),
                                    timeline_singleton_endpoints: Some((
                                        timeline_update_receiver,
                                        request_sender,
                                    )),
                                    timeline_subscriber: TimelineSubscriber::Running(
                                        timeline_subscriber_handler_task,
                                    ),
                                },
                            );
                            Cx::post_action(TimelineEndpointsRecreated { room_id: room_id.clone() });
                            SignalToUI::set_ui_signal();
                        }
                        Err(error) => {
                            error!("Failed to create thread-focused timeline for room {room_id}, thread {thread_root_event_id}: {error}");
                            let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                            if let Some(room_info) = all_joined_rooms.get_mut(&room_id) {
                                room_info
                                    .pending_thread_timelines
                                    .remove(&thread_root_event_id);
                            }
                            enqueue_popup_notification(
                                format!("Failed to load this thread: {}\n\nPlease try opening it again later.", stringify_timeline_load_error(&error)),
                                PopupKind::Error,
                                None,
                            );
                        }
                    }
                });
            }

            MatrixRequest::CloseThreadTimeline { room_id, thread_root_event_id } => {
                let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                let Some(room_info) = all_joined_rooms.get_mut(&room_id) else {
                    continue;
                };
                // Remove it from the pending set to handle the rare case where we showed the
                // thread timeline but then quickly hid it before its backend task could finish being set up.
                room_info.pending_thread_timelines.remove(&thread_root_event_id);
                // Remove and drop the entry (see [`PerTimelineDetails::drop()`] to abort its async task.
                if room_info.thread_timelines.remove(&thread_root_event_id).is_some() {
                    log!("Closed thread timeline for room {room_id}, thread {thread_root_event_id}.");
                }
            }

            MatrixRequest::Knock { room_or_alias_id, room_name_id, reason, server_names } => {
                let Some(client) = get_client() else { continue };
                let _knock_room_task = Handle::current().spawn(async move {
                    log!("Sending request to knock on room {room_or_alias_id}...");
                    // Show the success/failure popup here in case the UI screen that requested the knock
                    // has been hidden or navigated away from since then.
                    match client.knock(room_or_alias_id.clone(), reason, server_names).await {
                        Ok(room) => {
                            enqueue_popup_notification(
                                utils::stringify_knock_result(&room_name_id, None),
                                PopupKind::Success,
                                Some(4.0),
                            );
                            Cx::post_action(KnockResultAction::Knocked {
                                room_or_alias_id,
                                room,
                            });
                        }
                        Err(error) => {
                            error!("Failed to knock on room {room_or_alias_id}: {error:?}");
                            enqueue_popup_notification(
                                utils::stringify_knock_result(&room_name_id, Some(&error)),
                                PopupKind::Error,
                                None,
                            );
                            Cx::post_action(KnockResultAction::Failed {
                                room_or_alias_id,
                                error,
                            });
                        }
                    }
                });
            }

            MatrixRequest::InviteUser { room_id, user_id } => {
                let Some(client) = get_client() else { continue };
                let _invite_task = Handle::current().spawn(async move {
                    // We use `client.get_room()` here because the room might also be a space,
                    // not just a joined room.
                    if let Some(room) = client.get_room(&room_id) {
                        log!("Sending request to invite user {user_id} to room {room_id}...");
                        match room.invite_user_by_id(&user_id).await {
                            Ok(_) => Cx::post_action(InviteResultAction::Sent {
                                room_id,
                                user_id,
                            }),
                            Err(error) => {
                                error!("Failed to invite user {user_id} to room {room_id}: {error:?}");
                                Cx::post_action(InviteResultAction::Failed {
                                    room_id,
                                    user_id,
                                    error,
                                });
                            }
                        }
                    }
                    else {
                        error!("Room/Space not found for invite user request {room_id}, {user_id}");
                        Cx::post_action(InviteResultAction::Failed {
                            room_id,
                            user_id,
                            error: matrix_sdk::Error::UnknownError("Room/Space not found in client's known list.".into()),
                        })
                    }
                });
            }

            MatrixRequest::JoinRoom { room_name_id, alias, via } => {
                let Some(client) = get_client() else { continue };
                let _join_room_task = Handle::current().spawn(async move {
                    let room_id = room_name_id.room_id().clone();
                    log!("Sending request to join room {room_id}...");
                    let known_room = client.get_room(&room_id);
                    let was_invite = known_room.as_ref().is_some_and(|r| r.state() == RoomState::Invited);
                    let result = match (known_room.as_ref(), alias.as_deref()) {
                        (Some(room), None) if via.is_empty() => room.join().await.map(|_| room.clone()),
                        (_, Some(alias)) => client.join_room_by_id_or_alias(alias.into(), &via).await,
                        (_, None) => client.join_room_by_id_or_alias((&*room_id).into(), &via).await,
                    };
                    let joined_room = result.as_ref().ok().cloned();
                    // Show the success/failure popup here in case the UI screen that requested the join action
                    // has been hidden or navigated away from since then.
                    let result_action = match result {
                        Ok(room) => {
                            log!("Successfully joined room {room_id}.");
                            refresh_rooms_restricted_to(&client, &room_id);
                            // Until the room's state arrives, we don't know whether it's a space.
                            wait_for_create_event(&room).await;
                            let is_space = room.is_space();
                            // Its name might arrive even later, so we only rely on that if the user didn't see any name.
                            let room_name_id = if room_name_id.is_empty() { RoomNameId::from_room(&room).await } else { room_name_id };
                            enqueue_popup_notification(
                                format!(
                                    "Successfully joined {} \"{room_name_id}\".",
                                    if is_space { "space" } else { "room" },
                                ),
                                PopupKind::Success,
                                Some(4.0),
                            );
                            JoinRoomResultAction::Joined { room_id, is_space }
                        }
                        Err(e) => {
                            error!("Error joining room {room_id}: {e:?}");
                            enqueue_popup_notification(
                                utils::stringify_join_leave_error(&e, &room_name_id, true, was_invite),
                                PopupKind::Error,
                                None,
                            );
                            JoinRoomResultAction::Failed { room_id, error: e }
                        }
                    };
                    Cx::post_action(result_action);
                    // The rooms list won't load an old room that we just joined if we're already in the room
                    // that replaced it, so we load it ourselves.
                    if let Some(room) = joined_room {
                        load_outdated_room(&room).await;
                    }
                });
            }

            MatrixRequest::LeaveRoom { room_id } => {
                let Some(client) = get_client() else { continue };
                let _leave_room_task = Handle::current().spawn(async move {
                    log!("Sending request to leave room {room_id}...");
                    let Some(room) = client.get_room(&room_id) else {
                        error!("BUG: client could not get room with ID {room_id}");
                        enqueue_popup_notification(
                            "Failed to leave room: Robrix couldn't locate it.",
                            PopupKind::Error,
                            None,
                        );
                        Cx::post_action(LeaveRoomResultAction::Failed {
                            room_id,
                            error: matrix_sdk::Error::UnknownError("Client couldn't locate room to leave it.".into()),
                        });
                        return;
                    };
                    // Rejecting an invite is the same as leaving a room, but is phrased differently.
                    let was_invite = room.state() == RoomState::Invited;
                    let was_outdated = is_outdated_room(&room);
                    let room_name_id = RoomNameId::from_room(&room).await;
                    let result_action = match room.leave().await {
                        Ok(()) => {
                            log!("Successfully left room {room_id}.");
                            refresh_rooms_restricted_to(&client, &room_id);
                            // The room list service doesn't track outdated rooms, so it won't remove this one for us.
                            if was_outdated {
                                ALL_JOINED_ROOMS.lock().unwrap().remove(&room_id);
                                enqueue_rooms_list_update(RoomsListUpdate::RemoveRoom {
                                    room_id: room_id.clone(),
                                    is_space: room.is_space(),
                                    new_state: RoomState::Left,
                                });
                            }
                            enqueue_popup_notification(
                                if was_invite {
                                    format!("Successfully rejected the invite to \"{room_name_id}\".")
                                } else {
                                    format!("Successfully left \"{room_name_id}\".")
                                },
                                PopupKind::Success,
                                Some(5.0),
                            );
                            LeaveRoomResultAction::Left { room_id }
                        }
                        Err(e) => {
                            error!("Error leaving room {room_id}: {e:?}");
                            enqueue_popup_notification(
                                utils::stringify_join_leave_error(&e, &room_name_id, false, was_invite),
                                PopupKind::Error,
                                None,
                            );
                            LeaveRoomResultAction::Failed { room_id, error: e }
                        }
                    };
                    Cx::post_action(result_action);
                });
            }

            MatrixRequest::ConfirmLeavingRoom { details } => {
                let Some(client) = get_client() else { continue };
                let _confirm_leaving_task = Handle::current().spawn(async move {
                    let impact = match client.get_room(details.room_id()) {
                        Some(room) => LeaveImpact::of_leaving(&room).await,
                        // Leaving this room will fail too, which then tells the user why.
                        None => LeaveImpact::default(),
                    };
                    Cx::post_action(JoinLeaveRoomModalAction::Open {
                        kind: JoinLeaveModalKind::LeaveRoom { details, impact },
                        show_tip: false,
                    });
                });
            }

            MatrixRequest::GetRoomMembers { timeline_kind, memberships, local_only } => {
                // This can race with the room being left, so it's not a bug.
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("Ignoring get room members request for {timeline_kind}, which no longer exists");
                    continue;
                };

                let _get_members_task = Handle::current().spawn(async move {
                    fetch_room_members(timeline.room(), memberships, local_only, |result| {
                        let update = match result {
                            Ok((members, is_complete)) => {
                                log!("Got {} members for {timeline_kind}", members.len());
                                TimelineUpdate::RoomMembersListFetched { members, is_complete }
                            }
                            Err(error) => {
                                error!("Failed to get members for {timeline_kind}: {error}");
                                TimelineUpdate::RoomMembersListFetchFailed { error }
                            }
                        };
                        if sender.send(update).is_err() {
                            error!("Failed to send fetched room members to UI for {timeline_kind}");
                        }
                        SignalToUI::set_ui_signal();
                    }).await;
                });
            }

            MatrixRequest::GetRoomMembersList { room_id, local_only } => {
                let Some(client) = get_client() else { continue };
                let _get_members_task = Handle::current().spawn(async move {
                    let Some(room) = client.get_room(&room_id) else {
                        Cx::post_action(RoomMembersFetchAction::Failed {
                            room_id,
                            error: String::from("room not found"),
                        });
                        return;
                    };
                    fetch_room_members(&room, LISTED_MEMBERSHIPS, local_only, |result| {
                        let room_id = room_id.clone();
                        Cx::post_action(match result {
                            Ok((members, _)) => RoomMembersFetchAction::Fetched { room_id, members: Arc::new(members) },
                            Err(error) => RoomMembersFetchAction::Failed { room_id, error },
                        });
                    }).await;
                });
            }

            MatrixRequest::GetRoomPreview { room_or_alias_id, via, response_mode } => {
                let Some(client) = get_client() else { continue };
                let _fetch_task = Handle::current().spawn(async move {
                    let res = fetch_room_preview(&client, &room_or_alias_id, via).await;
                    match response_mode {
                        RoomPreviewResponseMode::Action => {
                            Cx::post_action(RoomPreviewAction::Fetched { room_or_alias_id, result: res });
                        }
                        RoomPreviewResponseMode::RoomPreviewCache => match res {
                            Ok(fetched) => enqueue_room_preview_update(RoomPreviewUpdate {
                                room_or_alias_id,
                                fetched,
                            }),
                            Err(e) => log!("Failed to get room preview for {room_or_alias_id:?}: {e:?}"),
                        },
                    }
                });
            }

            MatrixRequest::ResolveRoomLink { link, known_room_id } => {
                let Some(client) = get_client() else {
                    let result = Err(String::from("Couldn't open that link: you've been logged out."));
                    Cx::post_action(RoomLinkResolved { link, result });
                    continue;
                };
                let _resolve_room_link_task = Handle::current().spawn(async move {
                    let result = resolve_room_link(&client, &link, known_room_id).await;
                    Cx::post_action(RoomLinkResolved { link, result });
                });
            }

            MatrixRequest::LoadOutdatedRoom { room_id } => {
                let Some(client) = get_client() else { continue };
                let _load_outdated_room_task = Handle::current().spawn(async move {
                    let will_be_loaded = match client.get_room(&room_id) {
                        // The rooms list will load a room we just joined or created, it just hasn't yet.
                        Some(room) if is_listed_joined_room(&room) => true,
                        // It loads every invite too, e.g., one opened from a notification at startup.
                        Some(room) if room.state() == RoomState::Invited => true,
                        Some(room) => load_outdated_room(&room).await,
                        None => false,
                    };
                    if !will_be_loaded {
                        Cx::post_action(OutdatedRoomNotLoaded { room_id });
                    }
                });
            }

            MatrixRequest::GetRoomMembership { room_id } => {
                let Some(client) = get_client() else { continue };
                let _get_membership_task = Handle::current().spawn(async move {
                    let Some(room) = client.get_room(&room_id) else {
                        enqueue_room_membership_update(RoomMembershipUpdate { room_id, membership: None });
                        return;
                    };
                    let membership = room_membership(&room).await;
                    // If our membership changed while we were looking it up, the subscriber sends the newer one.
                    if room.state() == membership.state {
                        enqueue_room_membership_update(RoomMembershipUpdate { room_id, membership: Some(membership) });
                    }
                });
            }

            MatrixRequest::GetSuccessorRoomDetails { tombstoned_room_id } => {
                let Some(client) = get_client() else { continue };
                let (senders, successor_room) = {
                    let all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                    let Some(room_info) = all_joined_rooms.get(&tombstoned_room_id) else {
                        error!("BUG: tombstoned room {tombstoned_room_id} info not found for get successor room details request");
                        continue;
                    };
                    (
                        room_info.all_timeline_update_senders(),
                        room_info.main_timeline.timeline.room().successor_room(),
                    )
                };
                spawn_fetch_successor_room_preview(
                    client,
                    successor_room,
                    tombstoned_room_id,
                    senders,
                );
            }

            MatrixRequest::OpenOrCreateDirectMessage { user_profile, allow_create } => {
                let Some(client) = get_client() else { continue };
                let _create_dm_task = Handle::current().spawn(async move {
                    if let Some(room) = client.get_dm_room(&user_profile.user_id) {
                        log!("Found existing DM room: {}", room.room_id());
                        Cx::post_action(DirectMessageRoomAction::FoundExisting {
                            user_id: user_profile.user_id,
                            room_name_id: RoomNameId::from_room(&room).await,
                        });
                        return;
                    }
                    if !allow_create {
                        Cx::post_action(DirectMessageRoomAction::DidNotExist { user_profile });
                        return;
                    }
                    log!("Creating new DM room with {user_profile:?}...");
                    match client.create_dm(&user_profile.user_id).await {
                        Ok(room) => {
                            log!("Successfully created DM room: {}", room.room_id());
                            // The rooms list only gets a new room once its state arrives, so we wait for that too.
                            wait_for_create_event(&room).await;
                            Cx::post_action(DirectMessageRoomAction::NewlyCreated {
                                user_profile,
                                room_name_id: RoomNameId::from_room(&room).await,
                            });
                        },
                        Err(error) => {
                            error!("Failed to create DM with {user_profile:?}: {error}");
                            Cx::post_action(DirectMessageRoomAction::FailedToCreate {
                                user_profile,
                                error,
                            });
                        }
                    }
                });
            }

            MatrixRequest::CreateRoom { details } => {
                let Some(client) = get_client() else { continue };
                let _create_room_task = Handle::current().spawn(create_room(client, details));
            }

            MatrixRequest::GetRoomVersions => {
                let Some(client) = get_client() else { continue };
                let _room_versions_task = Handle::current().spawn(async move {
                    match client.homeserver_capabilities().room_versions().await {
                        Ok(room_versions) => Cx::post_action(CreateRoomAction::RoomVersions(room_versions)),
                        Err(e) => warning!("Failed to fetch the room versions that our homeserver supports: {e}"),
                    }
                });
            }

            MatrixRequest::GetUserProfile { user_id, room_id, local_only } => {
                let Some(client) = get_client() else { continue };
                let _fetch_task = Handle::current().spawn(async move {
                    // log!("Sending get user profile request: user: {user_id}, \
                    //     room: {room_id:?}, local_only: {local_only}...",
                    // );

                    let mut update = None;

                    if let Some(room_id) = room_id.as_ref() {
                        if let Some(room) = client.get_room(room_id) {
                            let member = if local_only {
                                room.get_member_no_sync(&user_id).await
                            } else {
                                // Loading the room's members can take a while, and it fails without a connection,
                                // so first show the profile that the user has according to the room's history.
                                if !room.are_members_synced() && let Some(profile) = room.find_profile_in_history(&user_id).await {
                                    enqueue_user_profile_update(UserProfileUpdate::UserProfileOnly(UserProfile {
                                        username: profile.content.displayname,
                                        user_id: user_id.clone(),
                                        avatar_state: AvatarState::Known(profile.content.avatar_url),
                                    }));
                                }
                                room.get_member(&user_id).await
                            };
                            if let Ok(Some(room_member)) = member {
                                update = Some(UserProfileUpdate::Full {
                                    new_profile: UserProfile::from(&room_member),
                                    room_id: room_id.to_owned(),
                                    room_member,
                                });
                            } else {
                                // log!("User profile request: user {user_id} was not a member of room {room_id}");
                            }
                        } else {
                            log!("User profile request: client could not get room with ID {room_id}");
                        }
                    }

                    if !local_only {
                        if update.is_none() {
                            match client.account().fetch_user_profile_of(&user_id).await {
                                Ok(response) => {
                                    update = Some(UserProfileUpdate::UserProfileOnly(
                                        UserProfile {
                                            username: response.get_static::<DisplayName>().ok().flatten(),
                                            user_id: user_id.clone(),
                                            avatar_state: response.get_static::<AvatarUrl>()
                                                .ok()
                                                .map_or(AvatarState::Unknown, AvatarState::Known),
                                        }
                                    ));
                                }
                                // Servers answer 404 for a user with no name or avatar (or no such user), so that's just an empty profile.
                                Err(e) if matches!(e.client_api_error_kind(), Some(ErrorKind::NotFound)) => {
                                    update = Some(UserProfileUpdate::UserProfileOnly(
                                        UserProfile {
                                            username: None,
                                            user_id: user_id.clone(),
                                            avatar_state: AvatarState::Known(None),
                                        }
                                    ));
                                }
                                Err(e) => log!("User profile request: failed to fetch the profile of user {user_id}: {e}"),
                            }
                        }

                        match update.as_mut() {
                            Some(UserProfileUpdate::Full { new_profile, room_member, .. }) if new_profile.username.is_none() => {
                                if let Ok(response) = client.account().fetch_user_profile_of(&user_id).await {
                                    new_profile.username = response.get_static::<DisplayName>().ok().flatten();
                                    if room_member.left_without_profile() {
                                        new_profile.avatar_state = AvatarState::Known(response.get_static::<AvatarUrl>().ok().flatten());
                                    }
                                }
                            }
                            _ => { }
                        }
                    }

                    // Even if we didn't get room-specific member info, we still need to send an error update
                    // to ensure that the cache entry transitions from Requested to Failed.
                    let missing_member_room_id = room_id.clone()
                        .filter(|_| !local_only)
                        .filter(|_| !matches!(update, Some(UserProfileUpdate::Full { .. })));

                    if let Some(upd) = update {
                        // log!("Successfully completed get user profile request: user: {user_id}, room: {room_id:?}, local_only: {local_only}.");
                        enqueue_user_profile_update(upd);
                    } else {
                        log!("Failed to get user profile: user: {user_id}, room: {room_id:?}, local_only: {local_only}.");
                        if !local_only {
                            enqueue_user_profile_update(UserProfileUpdate::UserProfileFailed { user_id: user_id.clone() });
                        }
                    }

                    if let Some(room_id) = missing_member_room_id {
                        enqueue_user_profile_update(UserProfileUpdate::RoomMemberFailed {
                            user_id,
                            room_id,
                        });
                    }
                });
            }

            MatrixRequest::GetMatchingRooms { query, request_id, owner } => {
                let Some(client) = get_client() else { continue };
                let _match_task = Handle::current().spawn(async move {
                    let items = rank_matching_rooms(&client, &query).await;
                    Cx::post_action(MentionMatches::new(request_id, owner, items));
                });
            }

            MatrixRequest::ResolveRoomSearchQuery { query } => {
                let Some(client) = get_client() else { continue };
                let _resolve_task = Handle::current().spawn(crate::directory_search::resolve_room_search_query(client, query));
            }

            MatrixRequest::ResolveUserSearchQuery { query } => {
                let Some(client) = get_client() else { continue };
                let _resolve_task = Handle::current().spawn(crate::directory_search::resolve_user_search_query(client, query));
            }

            MatrixRequest::SearchRoomDirectory { query, kind, server, next_batch } => {
                let Some(client) = get_client() else { continue };
                let _search_task = Handle::current().spawn(crate::directory_search::search_room_directory(client, query, kind, server, next_batch));
            }

            MatrixRequest::SearchUserDirectory { query, limit } => {
                let Some(client) = get_client() else { continue };
                let _search_task = Handle::current().spawn(crate::directory_search::search_user_directory(client, query, limit));
            }

            MatrixRequest::GetNumberUnreadMessages { timeline_kind } => {
                // The SDK only tracks unread counts per room, not per thread.
                let TimelineKind::MainRoom { .. } = &timeline_kind else { continue };
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("Skipping get number of unread messages request for {timeline_kind}");
                    continue;
                };

                let _get_unreads_task = Handle::current().spawn(async move {
                    match sender.send(TimelineUpdate::NewUnreadMessagesCount(
                        UnreadMessageCount::Known(timeline.room().num_unread_messages())
                    )) {
                        Ok(_) => SignalToUI::set_ui_signal(),
                        Err(e) => log!("Failed to send timeline update: {e:?} for GetNumberUnreadMessages request for {timeline_kind}"),
                    }
                    if let TimelineKind::MainRoom { room_id } = timeline_kind {
                        enqueue_rooms_list_update(RoomsListUpdate::UpdateNumUnreadMessages {
                            room_id,
                            is_marked_unread: None,
                            unread_messages: UnreadMessageCount::Known(timeline.room().num_unread_messages()),
                            unread_mentions: get_num_unread_mentions(timeline.room()),
                        });
                    }
                });
            }

            MatrixRequest::SetUnreadFlag { room_id, mark_as_unread } => {
                let Some(main_timeline) = get_room_timeline(&room_id) else {
                    log!("BUG: skipping set unread flag request for not-yet-known room {room_id}");
                    continue;
                };
                submit_room_actions(&executor, main_timeline.room(), vec![RoomAction::SetUnreadFlag { is_marked_unread: mark_as_unread }]);
            }

            MatrixRequest::MarkRoomAsRead { room_id } => {
                let Some(main_timeline) = get_room_timeline(&room_id) else {
                    log!("BUG: skipping mark-as-read request for not-yet-known room {room_id}");
                    continue;
                };
                let executor = executor.clone();
                let _mark_read_task = Handle::current().spawn(async move {
                    let room = main_timeline.room();
                    let mut actions = Vec::new();
                    if let Some(latest_event_id) = main_timeline.latest_event_id().await {
                        // The room's receipt covers older events in threads too, so only threads with newer events need their own,
                        // at their newest event from someone else.
                        let mut main_receipt_event_id = latest_event_id.clone();
                        let mut thread_targets: Vec<(OwnedEventId, OwnedEventId)> = Vec::new();
                        for (event_id, root_event_id) in get_newest_events(room).await {
                            let Some(root_event_id) = root_event_id else {
                                main_receipt_event_id = event_id;
                                break;
                            };
                            if !thread_targets.iter().any(|(root, _)| *root == root_event_id) {
                                thread_targets.push((root_event_id, event_id));
                            }
                        }
                        actions.extend(thread_targets.into_iter().map(|(root_event_id, event_id)| RoomAction::Read {
                            thread: ReceiptThread::Thread(root_event_id),
                            event_id,
                            fallback_event_id: None,
                        }));
                        actions.push(RoomAction::Read {
                            thread: ReceiptThread::Unthreaded,
                            event_id: main_receipt_event_id,
                            fallback_event_id: None,
                        });
                        // The fully-read marker has to stay on an event that the timeline shows.
                        actions.push(RoomAction::MoveReadMarker { event_id: latest_event_id });
                    } else {
                        if room.num_unread_messages() > 0 {
                            warning!("Room {room_id} has unread messages but no timeline events, so we can only clear its unread flag.");
                        }
                        // Any events we do have are in threads, so a receipt on the newest one covers the unread mentions in them.
                        if let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), &room_id).await
                            && let Ok(Some(event_id)) = event_cache.rfind_map_event_in_memory_by(|event| event.event_id().map(ToOwned::to_owned)).await
                        {
                            actions.push(RoomAction::Read { thread: ReceiptThread::Unthreaded, event_id, fallback_event_id: None });
                        }
                    }
                    actions.push(RoomAction::SetUnreadFlag { is_marked_unread: false });
                    submit_room_actions(&executor, room, actions);
                    let user_id = room.own_user_id().to_owned();
                    let _ = executor.send(ExecutorRequest::OwnReceiptAdded { user_id, receipt: OwnReceipt::Room { room_id } });
                });
            }

            MatrixRequest::SetIsFavorite { room_id, is_favorite } => {
                let Some(main_timeline) = get_room_timeline(&room_id) else {
                    log!("BUG: skipping set favorite flag request for not-yet-known room {room_id}");
                    continue;
                };
                submit_room_actions(&executor, main_timeline.room(), vec![RoomAction::SetTag { tag: TagName::Favorite, is_set: is_favorite }]);
            }

            MatrixRequest::SetIsLowPriority { room_id, is_low_priority } => {
                let Some(main_timeline) = get_room_timeline(&room_id) else {
                    log!("BUG: skipping set low priority flag request for not-yet-known room {room_id}");
                    continue;
                };
                submit_room_actions(&executor, main_timeline.room(), vec![RoomAction::SetTag { tag: TagName::LowPriority, is_set: is_low_priority }]);
            }

            MatrixRequest::SetRoomNotificationMode { room_id, mode } => {
                // A room info pane's subscriber task changes the mode, as it keeps its notification settings up to date.
                if let Some(subscriber) = ALL_JOINED_ROOMS.lock().unwrap()
                    .get(&room_id)
                    .and_then(|room_info| room_info.room_info_subscriber.as_ref())
                    && subscriber.requests.send(mode).is_ok()
                {
                    continue;
                }
                let Some(room) = get_client().and_then(|client| client.get_room(&room_id)) else {
                    error!("BUG: skipping set notification mode request for unknown room {room_id}");
                    enqueue_popup_notification(
                        "Failed to change the room's notifications: Robrix couldn't locate it.",
                        PopupKind::Error,
                        None,
                    );
                    continue;
                };
                Handle::current().spawn(set_room_notification_mode(room, mode));
            }

            MatrixRequest::GetAccountNotificationRules => {
                let _ = account_notification_rules_requests.send(None);
            }

            MatrixRequest::ChangeAccountNotificationRules { change } => {
                let _ = account_notification_rules_requests.send(Some(change));
            }

            MatrixRequest::SetAvatar { avatar_url } => {
                let Some(client) = get_client() else { continue };
                let _set_avatar_task = Handle::current().spawn(async move {
                    let is_removing = avatar_url.is_none();
                    log!("Sending request to {} avatar...", if is_removing { "remove" } else { "set" });
                    let result = client.account().set_avatar_url(avatar_url.as_deref()).await;
                    match result {
                        Ok(_) => {
                            log!("Successfully {} avatar.", if is_removing { "removed" } else { "set" });
                            Cx::post_action(AccountDataAction::AvatarChanged(avatar_url));
                        }
                        Err(e) => {
                            let verb = if is_removing { "remove" } else { "set" };
                            error!("Failed to {verb} avatar: {e:?}");
                            Cx::post_action(AccountDataAction::AvatarChangeFailed(
                                format!("Failed to {verb} avatar: {}", explain_matrix_error(&e))
                            ));
                        }
                    }
                });
            }

            MatrixRequest::UploadAvatar { file_data } => {
                let Some(client) = get_client() else { continue };
                let _upload_avatar_task = Handle::current().spawn(async move {
                    let result = match upload_avatar_image(&client, &file_data).await {
                        Ok(avatar_url) => client.account().set_avatar_url(Some(&avatar_url)).await
                            .map(|_| avatar_url)
                            .map_err(|e| avatar_rejection_message(&e, &utils::format_decimal_file_size(file_data.size), &file_data.mime_type)),
                        Err(err_msg) => Err(err_msg),
                    };
                    match result {
                        Ok(avatar_url) => {
                            log!("Successfully uploaded and set new avatar {avatar_url}.");
                            Cx::post_action(AccountDataAction::AvatarChanged(Some(avatar_url)));
                        }
                        Err(err_msg) => {
                            Cx::post_action(AccountDataAction::AvatarChangeFailed(err_msg));
                        }
                    }
                });
            }

            MatrixRequest::SetDisplayName { new_display_name } => {
                let Some(client) = get_client() else { continue };
                let _set_display_name_task = Handle::current().spawn(async move {
                    let is_removing = new_display_name.is_none();
                    log!("Sending request to {} display name{}...",
                        if is_removing { "remove" } else { "set" },
                        new_display_name.as_ref().map(|n| format!(" to '{n}'")).unwrap_or_default()
                    );
                    let result = client.account().set_display_name(new_display_name.as_deref()).await;
                    match result {
                        Ok(_) => {
                            log!("Successfully {} display name.", if is_removing { "removed" } else { "set" });
                            enqueue_popup_notification(
                                format!("Successfully {} display name.", if is_removing { "removed" } else { "updated" }),
                                PopupKind::Success,
                                Some(4.0),
                            );
                            Cx::post_action(AccountDataAction::DisplayNameChanged(new_display_name));
                        }
                        Err(e) => {
                            let verb = if is_removing { "remove" } else { "set" };
                            error!("Failed to {verb} display name: {e:?}");
                            let err_msg = format!("Failed to {verb} display name: {}", explain_matrix_error(&e));
                            enqueue_popup_notification(err_msg.clone(), PopupKind::Error, Some(5.0));
                            Cx::post_action(AccountDataAction::DisplayNameChangeFailed(err_msg));
                        }
                    }
                });
            }

            MatrixRequest::GetOwnDevice => {
                let Some(client) = get_client() else { continue };
                let _get_own_device_task = Handle::current().spawn(async move {
                    let device = match client.encryption().get_own_device().await {
                        Ok(device) => device,
                        Err(e) => {
                            error!("Failed to get own device: {e:?}");
                            None
                        }
                    };
                    Cx::post_action(AccountDataAction::OwnDeviceFetched(device.map(Box::new)));
                });
            }

            MatrixRequest::GetRecoveryState => {
                let Some(client) = get_client() else { continue };
                let mut e2ee_ready = e2ee_ready.clone();
                Handle::current().spawn(async move {
                    // Until the SDK finishes its post-login backup setup, the state can still flip.
                    let _ = e2ee_ready.wait_for(|is_ready| *is_ready).await;
                    Cx::post_action(RecoveryAction::StateChanged(client.encryption().recovery().state()));
                });
            }

            MatrixRequest::EnableRecovery => {
                let Some(client) = get_client() else { continue };
                let mut e2ee_ready = e2ee_ready.clone();
                Handle::current().spawn(async move {
                    // Otherwise we'd race the SDK's own post-login backup creation.
                    let _ = e2ee_ready.wait_for(|is_ready| *is_ready).await;
                    Cx::post_action(match client.encryption().recovery().enable().await {
                        Ok(key) => RecoveryAction::RecoveryKeyCreated(key),
                        Err(RecoveryError::BackupExistsOnServer) => RecoveryAction::BackupHeldByOtherDevice,
                        Err(e) => RecoveryAction::RecoveryFailed(describe_recovery_error("Could not set up key backup", &e)),
                    });
                });
            }

            MatrixRequest::ResetRecoveryKey => {
                let Some(client) = get_client() else { continue };
                let mut e2ee_ready = e2ee_ready.clone();
                Handle::current().spawn(async move {
                    let _ = e2ee_ready.wait_for(|is_ready| *is_ready).await;
                    let recovery = client.encryption().recovery();
                    Cx::post_action(if recovery.state() != RecoveryState::Enabled {
                        RecoveryAction::RecoveryFailed(String::from(
                            "Key backup isn't fully set up on this device, so the recovery key can't be changed yet."
                        ))
                    } else {
                        match recovery.reset_key().await {
                            Ok(key) => RecoveryAction::RecoveryKeyCreated(key),
                            Err(e) => RecoveryAction::RecoveryFailed(describe_recovery_error("Could not change the recovery key", &e)),
                        }
                    });
                });
            }

            MatrixRequest::RecoverWithKey { recovery_key } => {
                let Some(client) = get_client() else { continue };
                let mut e2ee_ready = e2ee_ready.clone();
                Handle::current().spawn(async move {
                    let _ = e2ee_ready.wait_for(|is_ready| *is_ready).await;
                    let is_device_verified = || client.encryption().verification_state().get() == VerificationState::Verified;
                    let was_device_verified = is_device_verified();
                    let recovery = client.encryption().recovery();
                    // `recover_and_fix_backup()` alone wouldn't tell us whether it replaced the backup.
                    let mut result = recovery.recover(&recovery_key).await;
                    let is_backup_replaced = matches!(result, Err(RecoveryError::SecretStorage(
                        SecretStorageError::InconsistentBackupDecryptionKey | SecretStorageError::MissingOrInvalidBackupDecryptionKey
                    )));
                    if is_backup_replaced {
                        result = recovery.recover_and_fix_backup(&recovery_key).await;
                    }
                    Cx::post_action(match result {
                        Ok(()) => RecoveryAction::Recovered { is_device_verified: is_device_verified(), is_backup_replaced },
                        // If nothing on the homeserver tells whether a key is correct, decrypting the secrets with it does.
                        Err(RecoveryError::SecretStorage(
                            SecretStorageError::SecretStorageKey(_) | SecretStorageError::ImportError { error: ImportError::Decryption(_), .. }
                        )) => RecoveryAction::RecoveryFailed(
                            String::from("That recovery key or security phrase isn't correct. Check it and try again.")
                        ),
                        Err(e) => RecoveryAction::RecoveryFailed(describe_recovery_error(
                            match (was_device_verified, is_device_verified()) {
                                (true, _) => "Could not restore from that recovery key",
                                (false, false) => "Could not verify this device",
                                (false, true) => "This device is now verified, but your encrypted messages could not be restored",
                            },
                            &e,
                        )),
                    });
                });
            }

            MatrixRequest::ResetIdentity => {
                let Some(client) = get_client() else { continue };
                if identity_reset.lock().unwrap().is_some() {
                    Cx::post_action(RecoveryAction::IdentityResetFailed {
                        error: String::from("An encryption identity reset is already in progress."),
                        is_incomplete: false,
                    });
                    continue;
                }
                let slot = identity_reset.clone();
                let mut e2ee_ready = e2ee_ready.clone();
                Handle::current().spawn(async move {
                    let _ = e2ee_ready.wait_for(|is_ready| *is_ready).await;
                    let recovery = client.encryption().recovery();
                    let handle = match recovery.reset_identity().await {
                        Ok(Some(handle)) => handle,
                        Ok(None) => return Cx::post_action(RecoveryAction::IdentityResetDone),
                        Err(e) => {
                            Cx::post_action(RecoveryAction::IdentityResetFailed {
                                error: describe_recovery_error("Could not reset your encryption identity", &e),
                                is_incomplete: false,
                            });
                            return Cx::post_action(RecoveryAction::StateChanged(recovery.state()));
                        }
                    };
                    // Browser stages also get the auth data we poll the homeserver with afterwards.
                    let approval = match handle.auth_type() {
                        CrossSigningResetAuthType::OAuth(info) => {
                            let mut auth = uiaa::OAuth::new();
                            auth.session = Some(info.session.clone());
                            Some((ApprovalMethod::Browser(info.approval_url.clone()), Some(AuthData::OAuth(auth))))
                        }
                        CrossSigningResetAuthType::Uiaa(info) => {
                            ApprovalMethod::from_uiaa_info(&client, info.auth_info()).map(|method| {
                                let browser_auth = matches!(method, ApprovalMethod::Browser(_))
                                    .then(|| AuthData::fallback_acknowledgement(info.session().to_owned()));
                                (method, browser_auth)
                            })
                        }
                    };
                    let Some((method, browser_auth)) = approval else {
                        handle.cancel().await;
                        return Cx::post_action(RecoveryAction::IdentityResetFailed {
                            error: String::from("Your homeserver requires an authentication method that Robrix doesn't support for resetting your encryption identity."),
                            is_incomplete: false,
                        });
                    };
                    slot.lock().unwrap().replace(IdentityReset {
                        handle: Arc::new(handle),
                        abandon: Arc::new(Notify::new()),
                        browser_auth,
                    });
                    Cx::post_action(RecoveryAction::IdentityResetNeedsApproval(method));
                });
            }

            MatrixRequest::ContinueIdentityReset { password } => {
                let Some(client) = get_client() else { continue };
                let reset = identity_reset.lock().unwrap().as_ref()
                    .map(|r| (r.handle.clone(), r.abandon.clone(), r.browser_auth.clone()));
                let Some((handle, abandon, browser_auth)) = reset else {
                    Cx::post_action(RecoveryAction::IdentityResetFailed {
                        error: String::from("No encryption identity reset is in progress."),
                        is_incomplete: false,
                    });
                    continue;
                };
                let slot = identity_reset.clone();
                Handle::current().spawn(async move {
                    let auth = match (browser_auth, password) {
                        (Some(auth), _) => auth,
                        (None, Some(password)) => {
                            let Some(user_id) = client.user_id() else { return };
                            let session = match handle.auth_type() {
                                CrossSigningResetAuthType::Uiaa(info) => Some(info.session().to_owned()),
                                CrossSigningResetAuthType::OAuth(_) => None,
                            };
                            password_auth_data(user_id, password, session)
                        }
                        (None, None) => return Cx::post_action(RecoveryAction::IdentityResetFailed {
                            error: String::from("Please enter your password."),
                            is_incomplete: false,
                        }),
                    };
                    let outcome = tokio::select! {
                        biased;
                        _ = abandon.notified() => None,
                        result = handle.reset(auth) => Some(result),
                    };
                    match outcome {
                        None => handle.cancel().await,
                        Some(Ok(())) => {
                            slot.lock().unwrap().take();
                            Cx::post_action(RecoveryAction::IdentityResetDone);
                        }
                        Some(Err(e)) => {
                            let error = if let RecoveryError::Sdk(Error::Timeout) = e {
                                String::from("Timed out waiting for the reset to be approved.")
                            } else if let RecoveryError::Sdk(sdk_error) = &e
                                && let Some(auth_error) = sdk_error.as_uiaa_response().and_then(|info| info.auth_error.as_ref())
                            {
                                format!("Your homeserver rejected that: {}", auth_error.message)
                            } else {
                                describe_recovery_error("Could not reset your encryption identity", &e)
                            };
                            Cx::post_action(RecoveryAction::IdentityResetFailed { error, is_incomplete: true });
                        }
                    }
                });
            }

            MatrixRequest::AbandonIdentityReset => {
                if let Some(reset) = identity_reset.lock().unwrap().take() {
                    reset.abandon.notify_one();
                    Cx::post_action(RecoveryAction::IdentityResetAbandoned);
                }
            }

            MatrixRequest::GetAccountManagementUrl => {
                let Some(client) = get_client() else { continue };
                let _account_management_url_task = Handle::current().spawn(async move {
                    let url = get_account_management_url(
                        &client, AccountManagementAction::Profile, AccountManagementActionData::Profile,
                    ).await;
                    Cx::post_action(AccountDataAction::AccountManagementUrlFetched(url));
                });
            }

            MatrixRequest::GetAccountDeletionUrl => {
                let Some(client) = get_client() else { continue };
                Handle::current().spawn(async move {
                    let url = get_account_management_url(
                        &client, AccountManagementAction::AccountDeactivate, AccountManagementActionData::AccountDeactivate,
                    ).await;
                    Cx::post_action(DeleteAccountModalAction::UrlFetched(url));
                });
            }

            MatrixRequest::RequestSelfVerification => {
                let Some(client) = get_client() else { continue };
                let _verify_task = Handle::current().spawn(
                    crate::verification::request_self_verification_handler(client)
                );
            }

            MatrixRequest::RequestUserVerification { user_id } => {
                let Some(client) = get_client() else { continue };
                let _verify_task = Handle::current().spawn(
                    crate::verification::request_user_verification_handler(client, user_id)
                );
            }

            MatrixRequest::GetUserVerificationState { user_id } => {
                let Some(client) = get_client() else { continue };
                let _get_verification_state_task = Handle::current().spawn(async move {
                    let state = match client.encryption().get_user_identity(&user_id).await {
                        Ok(identity) => identity.as_ref().map_or(UserVerificationState::Unverified, UserVerificationState::from),
                        Err(e) => {
                            error!("Failed to get the identity of {user_id}: {e:?}");
                            UserVerificationState::Unverified
                        }
                    };
                    enqueue_user_verification_update(UserVerificationUpdate::States(vec![(user_id, state)]));
                });
            }

            MatrixRequest::GetUserDevices { user_id, query_server } => {
                let Some(client) = get_client() else { continue };
                let _get_user_devices_task = Handle::current().spawn(
                    crate::verification::fetch_user_devices(client, user_id, query_server)
                );
            }

            MatrixRequest::AcknowledgeIdentityReset { user_id } => {
                let Some(client) = get_client() else { continue };
                let _acknowledge_task = Handle::current().spawn(async move {
                    let result = match client.encryption().get_user_identity(&user_id).await {
                        Ok(Some(identity)) if identity.has_verification_violation() => identity.withdraw_verification().await,
                        Ok(Some(identity)) => identity.pin().await,
                        Ok(None) => return,
                        Err(e) => Err(e),
                    };
                    if let Err(e) = result {
                        error!("Failed to acknowledge the identity reset of {user_id}: {e:?}");
                        enqueue_popup_notification(
                            format!("Couldn't accept {user_id}'s new identity: {STORAGE_PROBLEM_TEXT}"),
                            PopupKind::Error,
                            None,
                        );
                    }
                });
            }

            MatrixRequest::GetRoomDiagnostics { room_id } => {
                let Some(client) = get_client() else { continue };
                let _diagnostics_task = Handle::current().spawn(async move {
                    use std::fmt::Write as _;
                    let mut text = format!("Robrix diagnostics for room {room_id}\n");
                    let _ = writeln!(text, "Robrix version: {}", env!("CARGO_PKG_VERSION"));
                    if let Some(sync_service) = get_sync_service() {
                        let _ = writeln!(text, "Sync service state: {:?}", sync_service.state().get());
                    }

                    match client.get_room(&room_id) {
                        Some(room) => {
                            let _ = writeln!(text, "\n## Room info");
                            let _ = writeln!(text, "name: {:?}", room.cached_display_name());
                            let _ = writeln!(text, "topic: {:?}", room.topic());
                            let _ = writeln!(text, "canonical alias: {:?}, alt aliases: {:?}",
                                room.canonical_alias(), room.alt_aliases(),
                            );
                            let _ = writeln!(text, "state: {:?}, room version: {:?}, type: {:?}",
                                room.state(), room.version(), room.room_type(),
                            );
                            let _ = writeln!(text, "encryption: {:?}, public: {:?}, space: {:?}, direct: {:?}",
                                room.encryption_state(), room.is_public(), room.is_space(), room.is_direct().await,
                            );
                            let _ = writeln!(text, "join rule: {:?}, guest access: {:?}, history visibility: {:?}",
                                room.join_rule(), room.guest_access(), room.history_visibility(),
                            );
                            let _ = writeln!(text, "state fully synced: {}, partially synced: {}",
                                room.is_state_fully_synced(), room.is_state_partially_or_fully_synced(),
                            );
                            let _ = writeln!(text, "members: {:?} active service, {:?} direct targets, heroes: {:?}",
                                room.active_service_members_count(), room.direct_targets_length(),
                                room.heroes().await.iter().map(|h| h.user_id.as_str()).collect::<Vec<_>>(),
                            );
                            let _ = writeln!(text, "creators: {:?}, own user: {}", room.creators(), room.own_user_id());
                            let _ = writeln!(text, "successor (tombstone): {:?}", room.successor_room());
                            let _ = writeln!(text, "tags: {:?}", room.tags().await);
                            let _ = writeln!(text, "unread: {} messages, {} mentions, {} mentions in threads, {} notifications, \
                                {} messages that still notify, marked unread: {}",
                                room.num_unread_messages(), room.num_unread_mentions(), room.num_unread_thread_mentions(),
                                room.num_unread_notifications(), room.read_receipts().notifying_messages.len(), room.is_marked_unread(),
                            );
                            let _ = writeln!(text, "latest event timestamp: {:?}, recency stamp: {:?}",
                                room.latest_event_timestamp(), room.recency_stamp(),
                            );
                            let fully_read_event_id = room.account_data_static::<FullyReadEventContent>().await
                                .ok().flatten()
                                .and_then(|event| event.deserialize().ok())
                                .map(|event| event.content.event_id);
                            let _ = writeln!(text, "fully read event: {fully_read_event_id:?}");
                            let _ = writeln!(text, "pinned events: {:?}", room.pinned_event_ids());
                            let _ = writeln!(text, "last prev_batch token: {:?}", room.last_prev_batch());
                            let _ = writeln!(text, "avatar url: {:?}", room.avatar_url());
                            let _ = writeln!(text, "latest event: {:?}", room.latest_event().await);
                        }
                        None => { let _ = writeln!(text, "\n## Room was NOT found in the client!"); }
                    }

                    let _ = writeln!(text, "\n## Robrix timeline state");
                    {
                        let all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                        match all_joined_rooms.get(&room_id) {
                            Some(details) => {
                                let _ = writeln!(text, "subscriber running: {}, endpoints taken by UI: {}",
                                    matches!(details.main_timeline.timeline_subscriber, TimelineSubscriber::Running(_)),
                                    details.main_timeline.timeline_singleton_endpoints.is_none(),
                                );
                                let _ = writeln!(text, "typing notices subscribed: {}, pinned messages subscribers: {}, threads list subscribers: {}, room info subscribers: {}",
                                    details.typing_notice_subscriber.is_some(),
                                    details.pinned_messages_subscriber.as_ref().map_or(0, |p| p.subscribers.len()),
                                    details.threads_list_subscriber.as_ref().map_or(0, |t| t.subscribers.len()),
                                    details.room_info_subscriber.as_ref().map_or(0, |r| r.subscribers.len()),
                                );
                                let _ = writeln!(text, "thread timelines: {:?}, pending: {:?}",
                                    details.thread_timelines.keys().collect::<Vec<_>>(),
                                    details.pending_thread_timelines,
                                );
                            }
                            None => { let _ = writeln!(text, "Room is NOT in the list of all joined rooms!"); }
                        }
                    }

                    let _ = writeln!(text, "\n## Event cache");
                    let room_cache = match client.event_cache() {
                        Some(event_cache) => event_cache.room(&room_id).await.map_err(|e| e.to_string()),
                        None => Err(String::from("the event cache is disabled")),
                    };
                    match room_cache {
                        Ok((room_cache, _drop_handles)) => {
                            match room_cache.events().await {
                                Ok(events) => { let _ = writeln!(text, "loaded events: {}", events.len()); }
                                Err(e) => { let _ = writeln!(text, "couldn't load events: {e}"); }
                            }
                            for line in room_cache.debug_string().await {
                                let _ = writeln!(text, "{line}");
                            }
                        }
                        Err(e) => { let _ = writeln!(text, "unavailable: {e}"); }
                    }
                    Cx::post_action(RoomDiagnosticsReady { text });
                });
            }

            MatrixRequest::ClearEventCache => {
                let Some(client) = get_client() else { continue };
                let _clear_cache_task = Handle::current().spawn(async move {
                    let Some(event_cache) = client.event_cache() else { return };
                    match event_cache.clear_all_rooms().await {
                        Ok(()) => enqueue_popup_notification(
                            "Cleared all rooms' cached events.\n\n\
                            Timelines will now be re-fetched from your homeserver.",
                            PopupKind::Success,
                            Some(6.0),
                        ),
                        Err(e) => {
                            error!("Failed to clear the event cache: {e:?}");
                            enqueue_popup_notification(
                                format!("Failed to clear the event cache: {}", stringify_event_cache_error(&e)),
                                PopupKind::Error,
                                None,
                            );
                        }
                    }
                });
            }

            MatrixRequest::GenerateMatrixLink { room_id, event_id, use_matrix_scheme, join_on_click, copy_to_clipboard } => {
                let Some(client) = get_client() else { continue };
                let _gen_link_task = Handle::current().spawn(async move {
                    let result = if let Some(room) = client.get_room(&room_id) {
                        let link = if use_matrix_scheme {
                            if let Some(event_id) = event_id {
                                room.matrix_event_permalink(event_id).await
                                    .map(|uri| uri.to_string())
                            } else {
                                room.matrix_permalink(join_on_click).await
                                    .map(|uri| uri.to_string())
                            }
                        } else {
                            if let Some(event_id) = event_id {
                                room.matrix_to_event_permalink(event_id).await
                                    .map(|uri| uri.to_string())
                            } else {
                                room.matrix_to_permalink().await
                                    .map(|uri| uri.to_string())
                            }
                        };
                        link.map_err(|e| {
                            error!("Failed to generate a link to room {room_id}: {e:?}");
                            explain_matrix_error(&e).into_owned()
                        })
                    } else {
                        error!("Failed to generate a link to unknown room {room_id}");
                        Err(String::from("Robrix couldn't find this room."))
                    };
                    Cx::post_action(MatrixLinkAction { room_id, copy_to_clipboard, result });
                });
            }

            MatrixRequest::BlockUser { block, user_id } => {
                let Some(client) = get_client() else { continue };
                let _block_task = Handle::current().spawn(async move {
                    log!("Sending request to {}block user: {user_id}...", if block { "" } else { "un" });
                    let block_result = if block {
                        client.account().ignore_user(&user_id).await
                    } else {
                        client.account().unignore_user(&user_id).await
                    };

                    if let Err(e) = block_result {
                        error!("Failed to {}block user {user_id}: {e:?}", if block { "" } else { "un" });
                        enqueue_popup_notification(
                            format!("Couldn't {}block {user_id}: {}", if block { "" } else { "un" }, explain_matrix_error(&e)),
                            PopupKind::Error,
                            None,
                        );
                        return;
                    }
                    log!("Successfully {}blocked user {user_id}.", if block { "" } else { "un" });
                    enqueue_popup_notification(
                        format!("{} blocking {user_id}.", if block { "Now" } else { "No longer" }),
                        PopupKind::Success,
                        Some(4.0),
                    );
                    // Upon the next sync, the blocked user list will be updated, which will cause
                    // the matrix SDK to clear each timeline, at which point the visible timelines
                    // will re-paginate themselves.
                });
            }

            MatrixRequest::SendTypingNotice { room_id, typing } => {
                let Some(main_room_timeline) = get_room_timeline(&room_id) else {
                    log!("BUG: skipping send typing notice request for not-yet-known room {room_id}");
                    continue;
                };
                let _typing_task = Handle::current().spawn(async move {
                    if let Err(e) = main_room_timeline.room().typing_notice(typing).await {
                        error!("Failed to send typing notice to room {room_id}: {e:?}");
                    }
                });
            }

            MatrixRequest::SubscribeToTypingNotices { room_id, subscribe } => {
                let (main_timeline, timeline_update_sender, mut typing_notice_receiver) = {
                    let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                    let Some(jrd) = all_joined_rooms.get_mut(&room_id) else {
                        log!("BUG: room info not found for subscribe to typing notices request, room {room_id}");
                        continue;
                    };
                    let (main_timeline, receiver) = if subscribe {
                        if jrd.typing_notice_subscriber.is_some() {
                            warning!("Note: room {room_id} is already subscribed to typing notices.");
                            continue;
                        } else {
                            let main_timeline = jrd.main_timeline.timeline.clone();
                            let (drop_guard, receiver) = main_timeline.room().subscribe_to_typing_notifications();
                            jrd.typing_notice_subscriber = Some(drop_guard);
                            (main_timeline, receiver)
                        }
                    } else {
                        jrd.typing_notice_subscriber.take();
                        continue;
                    };
                    // Here: we don't have an existing subscriber running, so we fall through and start one.
                    (main_timeline, jrd.main_timeline.timeline_update_sender.clone(), receiver)
                };

                let _typing_notices_task = Handle::current().spawn(async move {
                    while let Ok(user_ids) = typing_notice_receiver.recv().await {
                        // log!("Received typing notifications for room {room_id}: {user_ids:?}");
                        let users = join_all(user_ids.into_iter().map(|user_id| {
                            let tl = main_timeline.clone();
                            async move {
                                tl.room().get_member_no_sync(&user_id).await
                                    .ok().flatten()
                                    .and_then(|m| m.display_name().map(|d| d.to_owned()))
                                    .unwrap_or_else(|| user_id.to_string())
                            }
                        })).await;
                        if let Err(e) = timeline_update_sender.send(TimelineUpdate::TypingUsers { users }) {
                            error!("Error: timeline update sender couldn't send the list of typing users: {e:?}");
                        }
                        SignalToUI::set_ui_signal();
                    }
                    // log!("Note: typing notifications recv loop has ended for room {}", room_id);
                });
            }

            MatrixRequest::SubscribeToOwnUserReadReceiptsChanged { room_id, subscribe } => {
                if !subscribe {
                    if let Some(task_handler) = subscribers_own_user_read_receipts.remove(&room_id) {
                        task_handler.abort();
                    }
                    continue;
                }
                let timeline_kind = TimelineKind::MainRoom { room_id: room_id.clone() };
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: skipping subscribe to own user read receipts changed request for room {room_id}");
                    continue;
                };

                let task_room_id = room_id.clone();
                let subscribe_own_read_receipt_task = Handle::current().spawn(async move {
                    let update_receiver = timeline.subscribe_own_user_read_receipts_changed().await;
                    pin_mut!(update_receiver);

                    while update_receiver.next().await.is_some() {
                        let unread_count = timeline.room().num_unread_messages();
                        let unread_mentions = get_num_unread_mentions(timeline.room());
                        match sender.send(TimelineUpdate::NewUnreadMessagesCount(
                            UnreadMessageCount::Known(unread_count)
                        )) {
                            Ok(_) => SignalToUI::set_ui_signal(),
                            Err(_) => error!("Failed to send unread message count update to timeline UI."),
                        }
                        enqueue_rooms_list_update(RoomsListUpdate::UpdateNumUnreadMessages {
                            room_id: task_room_id.clone(),
                            is_marked_unread: None,
                            unread_messages: UnreadMessageCount::Known(unread_count),
                            unread_mentions,
                        });
                    }
                });
                if let Some(old) = subscribers_own_user_read_receipts.insert(room_id, subscribe_own_read_receipt_task) {
                    old.abort();
                }
            }

            MatrixRequest::SubscribeToPinnedEventIds { timeline_kind, subscribe } => {
                if !subscribe {
                    if let Some(task_handler) = subscribers_pinned_events.remove(&timeline_kind) {
                        task_handler.abort();
                    }
                    continue;
                }
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: skipping subscribe to pinned events request for unknown timeline {timeline_kind}");
                    continue;
                };
                let subscribe_pinned_events_task = Handle::current().spawn(async move {
                    // Send an initial update, as a subscriber almost always wants an update
                    // when first subscribing; plus, the stream may not receive an update immediately.
                    let mut pinned_events = timeline.room().pinned_event_ids().unwrap_or_default();
                    match sender.send(TimelineUpdate::PinnedEventIds(pinned_events.clone())) {
                        Ok(()) => SignalToUI::set_ui_signal(),
                        Err(_) => log!("Failed to send initial pinned events update to UI."),
                    }
                    let update_receiver = timeline.room().pinned_event_ids_stream();
                    pin_mut!(update_receiver);
                    while let Some(new_pinned_events) = update_receiver.next().await {
                        // This stream receives updates to ANY change to the room's info, not just its pinned events.
                        if new_pinned_events == pinned_events {
                            continue;
                        }
                        pinned_events = new_pinned_events;
                        match sender.send(TimelineUpdate::PinnedEventIds(pinned_events.clone())) {
                            Ok(()) => SignalToUI::set_ui_signal(),
                            Err(e) => log!("Failed to send pinned events update: {e:?}"),
                        }
                    }
                });
                if let Some(old) = subscribers_pinned_events.insert(timeline_kind, subscribe_pinned_events_task) {
                    old.abort();
                }
            }

            MatrixRequest::SubscribeToUnreads { timeline_kind, subscribe } => {
                if let Some(old) = subscribers_unreads.remove(&timeline_kind) {
                    old.abort();
                }
                if !subscribe { continue }
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: skipping subscribe to unreads request for unknown timeline {timeline_kind}");
                    continue;
                };
                let task = Handle::current().spawn(unreads_subscriber_handler(timeline, timeline_kind.clone(), sender));
                subscribers_unreads.insert(timeline_kind, task);
            }

            MatrixRequest::SubscribeToIdentityResets { room_id, subscribe } => {
                let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                let Some(jrd) = all_joined_rooms.get_mut(&room_id) else {
                    log!("BUG: skipping subscribe to identity resets request for unknown room {room_id}");
                    continue;
                };
                if let Some(old) = jrd.identity_resets_subscriber.take() {
                    old.abort();
                }
                if subscribe {
                    jrd.identity_resets_subscriber = Some(Handle::current().spawn(
                        crate::verification::identity_resets_subscriber_handler(
                            jrd.main_timeline.timeline.room().clone(),
                            jrd.main_timeline.timeline_update_sender.clone(),
                        )
                    ));
                }
            }

            MatrixRequest::SubscribeToRoomData { room_id, kind, subscriber, subscribe } => {
                let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
                // A room that isn't loaded yet posts a `TimelineEndpointsRecreated` action once it is,
                // upon which its subscribers subscribe again.
                let Some(room_info) = all_joined_rooms.get_mut(&room_id) else { continue };
                let room = room_info.main_timeline.timeline.room().clone();
                match kind {
                    RoomDataKind::PinnedMessages => {
                        add_or_remove_room_data_subscriber(
                            &mut room_info.pinned_messages_subscriber,
                            subscriber,
                            subscribe,
                            |resend_notifier| {
                                ((), Handle::current().spawn(pinned_messages_subscriber_handler(room, resend_notifier)))
                            },
                        );
                    }
                    RoomDataKind::Threads => {
                        add_or_remove_room_data_subscriber(
                            &mut room_info.threads_list_subscriber,
                            subscriber,
                            subscribe,
                            |resend_notifier| {
                                let load_more = Arc::new(Notify::new());
                                let task = Handle::current().spawn(
                                    threads_list_subscriber_handler(room, resend_notifier, load_more.clone())
                                );
                                (load_more, task)
                            },
                        );
                    }
                    RoomDataKind::RoomInfo => {
                        add_or_remove_room_data_subscriber(
                            &mut room_info.room_info_subscriber,
                            subscriber,
                            subscribe,
                            |resend_notifier| {
                                let (new_modes_sender, new_modes) = tokio::sync::mpsc::unbounded_channel();
                                let task = Handle::current().spawn(
                                    room_info_subscriber_handler(room, resend_notifier, new_modes)
                                );
                                (new_modes_sender, task)
                            },
                        );
                    }
                }
            }

            MatrixRequest::PaginateThreadsList { room_id } => {
                if let Some(threads) = ALL_JOINED_ROOMS.lock().unwrap()
                    .get(&room_id)
                    .and_then(|room_info| room_info.threads_list_subscriber.as_ref())
                {
                    threads.requests.notify_one();
                }
            }

            MatrixRequest::QueryLoginMethods { homeserver } => {
                Handle::current().spawn(discover_login_methods(homeserver));
            }

            MatrixRequest::LoginViaBrowser { homeserver, kind } => {
                let cancel = Arc::new(Notify::new());
                browser_login_cancel = Some(cancel.clone());
                let (redirect_sender, redirects) = tokio::sync::mpsc::unbounded_channel();
                browser_login_redirects = Some(redirect_sender);
                Handle::current().spawn(
                    browser_login_task(kind, homeserver, cancel, redirects, login_sender.clone())
                );
            }

            MatrixRequest::CancelBrowserLogin => {
                if let Some(cancel) = browser_login_cancel.take() {
                    cancel.notify_one();
                }
                // We cancel the login first, since it fails once it can't get a redirect anymore.
                browser_login_redirects = None;
            }

            MatrixRequest::BrowserLoginRedirect { url } => {
                // The login that this redirect belongs to may have ended, e.g., in an earlier run of Robrix.
                if browser_login_redirects.as_ref().is_none_or(|redirects| redirects.send(url).is_err()) {
                    warning!("Got a login redirect, but no browser login is waiting for one.");
                    enqueue_popup_notification(
                        "That login has already ended. Please log in again.",
                        PopupKind::Warning,
                        None,
                    );
                }
            }

            MatrixRequest::FetchAvatar { mxc_uri, on_fetched } => {
                let Some(client) = get_client() else { continue };
                Handle::current().spawn(async move {
                    // log!("Sending fetch avatar request for {mxc_uri:?}...");
                    let media_request = MediaRequestParameters {
                        source: MediaSource::Plain(mxc_uri.clone()),
                        format: AVATAR_THUMBNAIL_FORMAT.into(),
                    };
                    let res = client.media().get_media_content(&media_request, true).await;
                    // log!("Fetched avatar for {mxc_uri:?}, succeeded? {}", res.is_ok());
                    on_fetched(AvatarUpdate { mxc_uri, avatar_data: res.map(|v| v.into()) });
                });
            }

            MatrixRequest::FetchMedia { media_request, on_fetched, destination, update_sender } => {
                let Some(client) = get_client() else { continue };
                
                let _fetch_task = Handle::current().spawn(async move {
                    // log!("Sending fetch media request for {media_request:?}...");
                    let res = client.media().get_media_content(&media_request, true).await;
                    on_fetched(&destination, media_request, res, update_sender);
                });
            }

            MatrixRequest::SendMessage {
                timeline_kind,
                message,
                replied_to,
                #[cfg(feature = "tsp")]
                sign_with_tsp,
            } => {
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for send message request");
                    continue;
                };

                // Spawn a new async task that will send the actual message.
                let _send_message_task = Handle::current().spawn(async move {
                    // Building the content parses Markdown or HTML, so we do it here rather than on the UI thread.
                    // If sending fails, we give the UI back the original `message` to restore.
                    let content = message.to_content();
                    log!("Sending message to {timeline_kind}: {content:?}...");
                    let content = {
                        #[cfg(not(feature = "tsp"))] {
                            content
                        }

                        #[cfg(feature = "tsp")] {
                            let mut content = content;
                            if sign_with_tsp {
                                log!("Signing message with TSP...");
                                match serde_json::to_vec(&content) {
                                    Ok(message_bytes) => {
                                        log!("Serialized message to bytes, length {}", message_bytes.len());
                                        match crate::tsp::sign_anycast_with_default_vid(&message_bytes) {
                                            Ok(signed_msg) => {
                                                log!("Successfully signed message with TSP, length {}", signed_msg.len());
                                                use matrix_sdk::ruma::serde::Base64;
                                                content.tsp_signature = Some(Base64::new(signed_msg));
                                            }
                                            Err(e) => {
                                                error!("Failed to sign message with TSP: {e:?}");
                                                enqueue_popup_notification(
                                                    format!("Failed to sign message with TSP: {e}"),
                                                    PopupKind::Error,
                                                    None,
                                                );
                                                let _ = sender.send(TimelineUpdate::SendFailedBeforeBeingQueued { message, replied_to });
                                                SignalToUI::set_ui_signal();
                                                return;
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        error!("Failed to serialize message to bytes for TSP signing: {e:?}");
                                        enqueue_popup_notification(
                                            format!("Failed to serialize message for TSP signing: {e}"),
                                            PopupKind::Error,
                                            None,
                                        );
                                        let _ = sender.send(TimelineUpdate::SendFailedBeforeBeingQueued { message, replied_to });
                                        SignalToUI::set_ui_signal();
                                        return;
                                    }
                                }
                            }
                            content
                        }
                    };

                    let r_or_m = if replied_to.is_some() { "reply" } else { "message" };
                    let content: AnyMessageLikeEventContent = if let Some(reply) = &replied_to {
                        let reply = Reply {
                            event_id: reply.event_id.clone(),
                            enforce_thread: reply.enforce_thread,
                            add_mentions: reply.add_mentions,
                        };
                        match timeline.room().make_reply_event(content.into(), reply).await {
                            Ok(content) => content.into(),
                            Err(e) => {
                                error!("Failed to build reply content to send to {timeline_kind}: {e:?}");
                                let room_name = RoomNameId::from_room(timeline.room()).await;
                                enqueue_popup_notification(
                                    format!("Couldn't send your reply in {room_name}: the message you're replying to couldn't be loaded."),
                                    PopupKind::Error,
                                    None,
                                );
                                let _ = sender.send(TimelineUpdate::SendFailedBeforeBeingQueued { message, replied_to });
                                SignalToUI::set_ui_signal();
                                return;
                            }
                        }
                    } else {
                        content.into()
                    };
                    match timeline.send(content).await {
                        Ok(_send_handle) => log!("Sent {r_or_m} to {timeline_kind}."),
                        Err(e) => {
                            error!("Failed to send {r_or_m} to {timeline_kind}: {e:?}");
                            let room_name = RoomNameId::from_room(timeline.room()).await;
                            enqueue_popup_notification(
                                format!("Couldn't send your {r_or_m} in {room_name}: {}", stringify_timeline_send_error(&e)),
                                PopupKind::Error,
                                None,
                            );
                            let _ = sender.send(TimelineUpdate::SendFailedBeforeBeingQueued { message, replied_to });
                        }
                    }
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::SendAttachment {
                upload_id,
                upload,
            } => {
                let timeline_kind = upload.timeline_kind.clone();
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for send attachment request");
                    enqueue_popup_notification(
                        "Cannot upload file: timeline not available.",
                        PopupKind::Error,
                        None,
                    );
                    SignalToUI::set_ui_signal();
                    continue;
                };

                #[cfg(feature = "tsp")]
                if upload.sign_with_tsp {
                    let _ = sender.send(TimelineUpdate::FileUploadError {
                        upload_id,
                        error: "TSP-signed attachment uploads are not supported yet.".to_string(),
                        retryable_upload: None,
                    });
                    SignalToUI::set_ui_signal();
                    continue;
                }

                let sender_clone = sender.clone();
                let (abort_handle, abort_registration) = futures_util::future::AbortHandle::new_pair();
                // Spawn a new async task to send the attachment.
                let _send_attachment_task = Handle::current().spawn(async move {
                    use matrix_sdk::attachment::{
                        AttachmentInfo,
                        BaseFileInfo, BaseImageInfo, BaseVideoInfo, BaseAudioInfo,
                    };
                    use matrix_sdk_ui::timeline::AttachmentConfig as TimelineAttachmentConfig;

                    // Create a new transaction ID for this so we can track it through the send queue.
                    let txn_id = TransactionId::new();
                    let queue_updates = timeline.room().send_queue().subscribe().await
                        .map(|(_local_echoes, receiver)| receiver);

                    // WE allow the upload to be cancelled up until the point where
                    // the messages has reached the send queue.
                    let queue_future = async {
                        let _ = sender_clone.send(TimelineUpdate::FileUploadStarted {
                            upload_id,
                            file_name: upload.file_data.file_name(),
                            in_reply_to: upload.in_reply_to.clone(),
                            abort_handle,
                        });
                        SignalToUI::set_ui_signal();

                        // Until the file is in the send queue, it'd be lost if Robrix closes, so we don't wait for long here.
                        // The SDK checks the limit again before it uploads the file.
                        let exceeded_limit = tokio::time::timeout(
                            UPLOAD_LIMIT_TIMEOUT,
                            exceeds_upload_limit(upload.file_data.size, &timeline_kind),
                        ).await;
                        if let Ok(Some(max_size)) = exceeded_limit {
                            let error = format!(
                                "file size of ({}) exceeds the homeserver's {} limit.",
                                utils::format_decimal_file_size(upload.file_data.size),
                                utils::format_decimal_file_size(max_size),
                            );
                            let _ = sender_clone.send(TimelineUpdate::FileUploadError {
                                upload_id,
                                error,
                                retryable_upload: None,
                            });
                            SignalToUI::set_ui_signal();
                            return false;
                        }

                        let bytes = match tokio::fs::read(upload.file_data.path()).await {
                            Ok(bytes) => bytes,
                            Err(e) => {
                                error!("Failed to read attachment {:?} for {timeline_kind}: {e:?}", upload.file_data.path());
                                let _ = sender_clone.send(TimelineUpdate::FileUploadError {
                                    upload_id,
                                    error: format!("couldn't read the file: {}", stringify_io_error(&e)),
                                    retryable_upload: Some(upload.clone()),
                                });
                                SignalToUI::set_ui_signal();
                                return false;
                            }
                        };

                        let file_data = &upload.file_data;
                        log!(
                            "Sending attachment to {timeline_kind}: {} ({} bytes)...",
                            file_data.file_name(),
                            file_data.size,
                        );

                        // Parse MIME type, falling back to octet-stream for unknown types
                        let content_type: Mime = file_data.mime_type.parse()
                            .unwrap_or(mime::APPLICATION_OCTET_STREAM);

                        // Decoding a big image or a video takes a while, so we get its info on a blocking thread.
                        let bytes = Arc::new(bytes);
                        let media_info = tokio::task::spawn_blocking({
                            let (content_type, path, bytes) = (content_type.clone(), file_data.path().to_owned(), Arc::clone(&bytes));
                            move || get_media_upload_info(&content_type, &path, &bytes)
                        });
                        // The file isn't in the send queue yet, so if that takes too long, we send it without its info.
                        let media_info = tokio::time::timeout(MEDIA_INFO_TIMEOUT, media_info).await
                            .map(Result::unwrap_or_default)
                            .unwrap_or_else(|_elapsed| {
                                warning!("Took too long to get the media info of {}", file_data.file_name());
                                Default::default()
                            });
                        // That thread is usually done with the bytes by now, so this doesn't copy them.
                        let bytes = Arc::try_unwrap(bytes).unwrap_or_else(|bytes| bytes.as_ref().clone());

                        // Create AttachmentInfo based on the MIME type
                        let size = matrix_sdk::ruma::UInt::try_from(file_data.size).ok();
                        let (width, height) = media_info.dimensions
                            .map(|(width, height)| (width.into(), height.into()))
                            .unzip();
                        let info = match content_type.type_() {
                            mime::IMAGE => AttachmentInfo::Image(BaseImageInfo {
                                width,
                                height,
                                size,
                                blurhash: media_info.blurhash,
                                is_animated: media_info.is_animated,
                            }),
                            mime::VIDEO => AttachmentInfo::Video(BaseVideoInfo {
                                width,
                                height,
                                duration: media_info.duration,
                                size,
                                blurhash: media_info.blurhash,
                            }),
                            mime::AUDIO => AttachmentInfo::Audio(BaseAudioInfo {
                                duration: media_info.duration,
                                size,
                                waveform: None,
                            }),
                            _ => AttachmentInfo::File(BaseFileInfo { size }),
                        };

                        if let Err(e) = timeline.send_attachment(
                            AttachmentSource::Data { bytes, filename: file_data.file_name() },
                            content_type,
                            TimelineAttachmentConfig {
                                txn_id: Some(txn_id.clone()),
                                info: Some(info),
                                thumbnail: media_info.thumbnail,
                                caption: file_data.caption.as_ref().map(TextMessageEventContent::plain),
                                in_reply_to: upload.in_reply_to.clone(),
                                ..Default::default()
                            },
                        ).use_send_queue().await {
                            error!("Failed to send attachment to {timeline_kind}: {e:?}");
                            let _ = sender_clone.send(TimelineUpdate::FileUploadError {
                                upload_id,
                                error: stringify_timeline_send_error(&e).to_owned(),
                                retryable_upload: Some(upload.clone()),
                            });
                            SignalToUI::set_ui_signal();
                            return false;
                        }
                        true
                    };
                    match Abortable::new(queue_future, abort_registration).await {
                        // Note: a cancel that lands in the brief window after this future has
                        // queued the message can't stop it, so the message still gets sent.
                        Ok(true) => { }
                        Ok(false) => return,
                        Err(_) => {
                            log!("Attachment upload task {upload_id:?} for {timeline_kind} was aborted.");
                            return;
                        }
                    }
                    log!("Successfully queued attachment to send to {timeline_kind}.");
                    // If the user cancels at this point, we have to discard the message via the send queue.
                    let _ = sender_clone.send(TimelineUpdate::FileUploadQueuing {
                        upload_id,
                        transaction_id: txn_id.clone(),
                    });
                    SignalToUI::set_ui_signal();

                    // If we're offline we ought to notify the upload modal so the user knows that
                    // nothing will happen until we're back online.
                    if is_offline() {
                        let _ = sender_clone.send(TimelineUpdate::FileUploadComplete { upload_id });
                        SignalToUI::set_ui_signal();
                        return;
                    }

                    let mut queue_updates = match queue_updates {
                        Ok(receiver) => receiver,
                        Err(_e) => {
                            error!("Couldn't watch the send queue for {timeline_kind}: {_e:?}");
                            let _ = sender_clone.send(TimelineUpdate::FileUploadComplete { upload_id });
                            SignalToUI::set_ui_signal();
                            return;
                        }
                    };
                    // Track the progress of this upload until it's sent, cancelled, or gives up,
                    // since we want to show its progress in the room input bar with as much detail as possible.
                    let mut last_percent = None;
                    loop {
                        let update = match queue_updates.recv().await {
                            Ok(update) => update,
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => break,
                        };
                        match update {
                            RoomSendQueueUpdate::MediaUpload { related_to, progress, .. }
                                if related_to == txn_id =>
                            {
                                let percent = (progress.total > 0)
                                    .then(|| upload_percent(progress.current, progress.total));
                                if last_percent == percent { continue }
                                last_percent = percent;
                                let _ = sender_clone.send(TimelineUpdate::FileUploadProgress {
                                    upload_id,
                                    current_bytes: progress.current,
                                    total_bytes: progress.total,
                                });
                            }
                            // From here on, the upload modal won't be shown,
                            // only the send status indicator by the message can show its status.
                            RoomSendQueueUpdate::SentEvent { transaction_id, .. }
                            | RoomSendQueueUpdate::CancelledLocalEvent { transaction_id }
                            | RoomSendQueueUpdate::SendError { transaction_id, .. }
                                if transaction_id == txn_id =>
                            {
                                let _ = sender_clone.send(TimelineUpdate::FileUploadComplete { upload_id });
                                SignalToUI::set_ui_signal();
                                break;
                            }
                            _ => continue,
                        }
                        SignalToUI::set_ui_signal();
                    }
                });
            }
            MatrixRequest::ReadReceipt { timeline_kind, event_id, receipt_type } => {
                let Some(timeline) = get_timeline(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found when sending read receipt, {event_id}");
                    continue;
                };
                let executor = executor.clone();

                // Unread counts get refreshed by the own_user_read_receipts subscriber,
                // so we don't need to send any updates to the UI here.
                let _send_rr_task = Handle::current().spawn(async move {
                    let mut actions = Vec::new();
                    let mut read_event_id = event_id.clone();
                    if matches!(receipt_type, ReceiptType::FullyRead) {
                        // The fully-read marker has to stay on an event that the timeline shows.
                        if let Some((_, event_id)) = timeline.receipt_target(receipt_type, &event_id).await {
                            actions.push(RoomAction::MoveReadMarker { event_id });
                        }
                        actions.push(RoomAction::SetUnreadFlag { is_marked_unread: false });
                    } else {
                        if let Some(newest_event_id) = get_newest_seen_event_id(&timeline, &timeline_kind, &event_id).await {
                            read_event_id = newest_event_id;
                        }
                        if let Some((thread, target_event_id)) = timeline.receipt_target(receipt_type, &read_event_id).await {
                            // The homeserver rejects an event that it thinks is in another timeline, but not one that the timeline shows.
                            let fallback_event_id = (target_event_id != event_id).then_some(event_id);
                            actions.push(RoomAction::Read { thread, event_id: target_event_id, fallback_event_id });
                        }
                    }
                    submit_room_actions(&executor, timeline.room(), actions);
                    let user_id = timeline.room().own_user_id().to_owned();
                    let receipt = OwnReceipt::Timeline { timeline: timeline_kind, event_id: read_event_id };
                    let _ = executor.send(ExecutorRequest::OwnReceiptAdded { user_id, receipt });
                });
            },

            MatrixRequest::MoveReadMarkerAfterLeaving { room_id, event_id } => {
                let Some(timeline) = get_room_timeline(&room_id) else {
                    log!("BUG: skipping move read marker request for not-yet-known room {room_id}");
                    continue;
                };
                let executor = executor.clone();
                let _move_marker_task = Handle::current().spawn(async move {
                    if timeline.room().is_marked_unread() { return }
                    if let Some((_, event_id)) = timeline.receipt_target(ReceiptType::FullyRead, &event_id).await {
                        submit_room_actions(&executor, timeline.room(), vec![RoomAction::MoveReadMarker { event_id }]);
                    }
                });
            }

            MatrixRequest::MarkMentionsAsSeen { room_id, event_ids } => {
                let Some(timeline) = get_room_timeline(&room_id) else {
                    log!("BUG: skipping mark mentions as seen request for not-yet-known room {room_id}");
                    continue;
                };
                let _mark_seen_task = Handle::current().spawn(async move {
                    let room = timeline.room();
                    let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), &room_id).await else { return };
                    if let Err(e) = event_cache.mark_mentions_as_seen(event_ids).await {
                        error!("Failed to mark mentions in room {room_id} as seen: {e:?}");
                    }
                });
            }

            MatrixRequest::GetUserReadReceipt { timeline_kind, user_id } => {
                let Some((timeline, sender)) = get_timeline_and_sender(&timeline_kind) else {
                    error!("BUG: {timeline_kind} not found when getting read receipt of user {user_id}");
                    enqueue_popup_notification(
                        format!("Couldn't look up read receipts in this {}.", timeline_kind.desc()),
                        PopupKind::Error,
                        Some(5.0),
                    );
                    continue;
                };

                let _get_rr_task = Handle::current().spawn(async move {
                    let mut event_id = timeline.latest_user_read_receipt_timeline_event_id(&user_id).await;
                    if event_id.is_none() {
                        // Some timeline events aren't separately visible, like edits or reactions,
                        // so we try to find the event that this receipt is shown *on*, e.g., the reacted-to event.
                        let mut candidates = vec![timeline.latest_user_read_receipt(&user_id).await];
                        if timeline_kind.thread_root_event_id().is_none() {
                            let room = timeline.room();
                            for receipt_type in [ReceiptEventType::Read, ReceiptEventType::ReadPrivate] {
                                candidates.push(
                                    room.load_user_receipt(receipt_type, &ReceiptThread::Unthreaded, &user_id).await.ok().flatten()
                                );
                            }
                        }
                        // find the latest (newest) event from the list of candidates
                        event_id = candidates.into_iter().flatten()
                            .max_by_key(|(_, receipt)| receipt.ts)
                            .map(|(ev_id, _)| ev_id);

                        if let Some(ev_id) = event_id {
                            event_id = Some(resolve_receipt_target(
                                timeline.room(),
                                ev_id,
                                timeline_kind.thread_root_event_id().is_some(),
                            ).await);
                        }
                    }
                    if sender.send(TimelineUpdate::UserReadReceiptFetched { user_id, event_id }).is_err() {
                        error!("Failed to send fetched user read receipt to UI for {timeline_kind}");
                    }
                    SignalToUI::set_ui_signal();
                });
            },

            MatrixRequest::GetRoomPowerLevels { room_id } => {
                let Some(client) = get_client() else { continue };
                let Some(room) = client.get_room(&room_id) else {
                    error!("Room {room_id} not found for room power levels request");
                    continue;
                };

                let Some(user_id) = current_user_id() else { continue };

                let _power_levels_task = Handle::current().spawn(async move {
                    match room.power_levels().await {
                        Ok(power_levels) => {
                            let user_power_levels = UserPowerLevels::from(&power_levels, &user_id);
                            // Spaces have no timelines, so for them we only post the action.
                            let timeline_update_senders = ALL_JOINED_ROOMS.lock().unwrap().get(&room_id)
                                .map(JoinedRoomDetails::all_timeline_update_senders)
                                .unwrap_or_default();
                            for sender in &timeline_update_senders {
                                let _ = sender.send(TimelineUpdate::UserPowerLevels(user_power_levels));
                            }
                            SignalToUI::set_ui_signal();
                            Cx::post_action(UserPowerLevelsUpdated { room_id, user_power_levels });
                        }
                        Err(e) => {
                            error!("Failed to fetch power levels for room {room_id}: {e:?}");
                        }
                    }
                });
            },

            MatrixRequest::GetPowerLevelsInRooms { room_ids, in_background } => {
                let rooms: Vec<Room> = get_client()
                    .map(|client| room_ids.iter().filter_map(|room_id| client.get_room(room_id)).collect())
                    .unwrap_or_default();
                let _power_levels_task = Handle::current().spawn(async move {
                    let user_power_levels: Vec<_> = stream::iter(rooms)
                        .map(|room| async move {
                            let user_power_levels = UserPowerLevels::from_room(&room, room.own_user_id()).await?;
                            Some((room.room_id().to_owned(), user_power_levels))
                        })
                        .buffer_unordered(if in_background { 1 } else { *MAX_CONCURRENCY })
                        .filter_map(std::future::ready)
                        .collect()
                        .await;
                    // We send this even if some rooms failed, so the rooms list never waits on them forever.
                    enqueue_rooms_list_update(RoomsListUpdate::UpdatePowerLevels { room_ids, user_power_levels });
                });
            },

            MatrixRequest::ToggleReaction { timeline_kind, timeline_event_id, reaction } => {
                let Some(timeline) = get_timeline(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for toggle reaction request");
                    continue;
                };

                let _toggle_reaction_task = Handle::current().spawn(async move {
                    log!("Sending toggle reaction {reaction:?} to {timeline_kind}: ...");
                    match timeline.toggle_reaction(&timeline_event_id, &reaction).await {
                        Ok(_send_handle) => {
                            log!("Sent toggle reaction {reaction:?} to {timeline_kind}.");
                            SignalToUI::set_ui_signal();
                        },
                        Err(e) => {
                            error!("Failed to send toggle reaction to {timeline_kind}; error: {e:?}");
                            enqueue_popup_notification(format!("Couldn't react to this message: {}", stringify_timeline_send_error(&e)), PopupKind::Error, Some(8.0));
                        }
                    }
                });
            },

            MatrixRequest::SendPoll { timeline_kind, poll } => {
                let Some(timeline) = get_timeline(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for send poll request");
                    enqueue_popup_notification("Couldn't send your poll: this room isn't available right now.", PopupKind::Error, None);
                    continue;
                };
                let _send_poll_task = Handle::current().spawn(async move {
                    let content = AnyMessageLikeEventContent::UnstablePollStart(UnstablePollStartEventContent::New(poll));
                    match timeline.send(content).await {
                        Ok(_send_handle) => log!("Sent poll to {timeline_kind}."),
                        Err(e) => {
                            error!("Failed to send poll to {timeline_kind}: {e:?}");
                            let room_name = RoomNameId::from_room(timeline.room()).await;
                            enqueue_popup_notification(
                                format!("Couldn't send your poll in {room_name}: {}", stringify_timeline_send_error(&e)),
                                PopupKind::Error,
                                None,
                            );
                        }
                    }
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::EditPoll { timeline_kind, timeline_event_item_id, fallback_text, poll, only_if_no_other_votes } => {
                let Some(timeline) = get_timeline(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for edit poll request");
                    Cx::post_action(PollEditorModalAction::EditResult {
                        timeline_event_item_id,
                        result: Err(PollEditError::Failed("this room isn't available right now.".into())),
                    });
                    SignalToUI::set_ui_signal();
                    continue;
                };
                let _edit_poll_task = Handle::current().spawn(async move {
                    let result = edit_poll(&timeline, &timeline_event_item_id, fallback_text, poll, only_if_no_other_votes).await;
                    match &result {
                        Ok(()) => log!("Edited poll {timeline_event_item_id:?} in {timeline_kind}."),
                        Err(e) => error!("Didn't edit poll {timeline_event_item_id:?} in {timeline_kind}: {e:?}"),
                    }
                    Cx::post_action(PollEditorModalAction::EditResult { timeline_event_item_id, result });
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::RespondToPoll { room_id, poll_start_event_id, vote } => {
                let Some(room) = get_client().and_then(|client| client.get_room(&room_id)) else {
                    error!("Room {room_id} not found for poll response request");
                    continue;
                };
                submit_room_actions(&executor, &room, vec![RoomAction::Vote { poll_start_event_id, vote }]);
            }

            MatrixRequest::EndPoll { timeline_kind, poll_start_event_id } => {
                let Some(timeline) = get_timeline(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for end poll request");
                    enqueue_popup_notification("Couldn't end the poll: this room isn't available right now.", PopupKind::Error, None);
                    continue;
                };
                // The user's own vote has to get there first. If it hasn't been sent yet, it goes into the same send queue as the end.
                let (reply, unsent_vote) = oneshot::channel();
                let _ = executor.send(ExecutorRequest::TakeUnsentVote {
                    room_id: timeline_kind.room_id().clone(),
                    poll_start_event_id: poll_start_event_id.clone(),
                    reply,
                });
                let _end_poll_task = Handle::current().spawn(async move {
                    if let Ok(Some(mut vote)) = unsent_vote.await {
                        let content = AnyMessageLikeEventContent::UnstablePollResponse(
                            UnstablePollResponseEventContent::new(vote.answers.clone(), poll_start_event_id.clone())
                        );
                        vote.status = match timeline.send(content).await {
                            Ok(_send_handle) => PollVoteStatus::Sent,
                            Err(e) => {
                                error!("Failed to send the user's vote before ending the poll in {timeline_kind}: {e:?}");
                                PollVoteStatus::Dropped
                            }
                        };
                        update_poll_vote_in_room(timeline_kind.room_id(), &poll_start_event_id, &vote);
                    }
                    // Like other clients, we name the poll's top answers in the fallback text.
                    let fallback_text = timeline.item_by_event_id(&poll_start_event_id).await
                        .and_then(|item| item.content().as_poll().map(poll_end_fallback_text))
                        .unwrap_or_else(|| "The poll has closed.".into());
                    let content = AnyMessageLikeEventContent::UnstablePollEnd(
                        UnstablePollEndEventContent::new(fallback_text, poll_start_event_id)
                    );
                    match timeline.send(content).await {
                        Ok(_send_handle) => log!("Sent poll end to {timeline_kind}."),
                        Err(e) => {
                            error!("Failed to end poll in {timeline_kind}: {e:?}");
                            let room_name = RoomNameId::from_room(timeline.room()).await;
                            enqueue_popup_notification(
                                format!("Couldn't end the poll in {room_name}: {}", stringify_timeline_send_error(&e)),
                                PopupKind::Error,
                                None,
                            );
                        }
                    }
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::AddRecentEmoji { emoji } => {
                let Some(user_id) = current_user_id() else { continue };
                let _ = recent_emoji_writer.send((user_id, emoji));
            },

            MatrixRequest::SaveMediaPreviewConfig { changes } => {
                let Some(user_id) = current_user_id() else { continue };
                let _ = media_preview_config_writer.send((user_id, changes));
            },

            MatrixRequest::RedactMessage { timeline_kind, timeline_event_id, reason } => {
                let Some(timeline) = get_timeline(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for redact message request");
                    continue;
                };

                let _redact_task = Handle::current().spawn(async move {
                    match timeline.redact(&timeline_event_id, reason.as_deref()).await {
                        Ok(()) => log!("Requested redaction of {timeline_event_id:?} in {timeline_kind}."),
                        Err(e) => {
                            error!("Failed to redact message in {timeline_kind}; error: {e:?}");
                            let msg = match (&timeline_event_id, &e) {
                                (TimelineEventItemId::TransactionId(_), matrix_sdk_ui::timeline::Error::RedactError(RedactError::InvalidLocalEchoState)) =>
                                    "This message was already sent, so it can't be cancelled. You can delete it instead.".to_string(),
                                (TimelineEventItemId::TransactionId(_), e) => format!("Couldn't cancel sending this message: {}", stringify_timeline_send_error(e)),
                                (_, e) => format!("Couldn't delete this message: {}", stringify_timeline_send_error(e)),
                            };
                            enqueue_popup_notification(msg, PopupKind::Error, Some(8.0));
                        }
                    }
                });
            },

            MatrixRequest::Report { target, reason } => {
                let Some(client) = get_client() else { continue };
                let _report_task = Handle::current().spawn(moderation::report(client, target, reason));
            },

            MatrixRequest::ModerateMember { moderation, reason } => {
                let Some(client) = get_client() else { continue };
                let _moderate_task = Handle::current().spawn(moderation::moderate_member(client, moderation, reason));
            },

            MatrixRequest::GetMemberAbilities { room_id, user_id } => {
                let Some(client) = get_client() else { continue };
                let _abilities_task = Handle::current().spawn(moderation::fetch_member_abilities(client, room_id, user_id));
            },

            MatrixRequest::GetUserJoinDate { room_id, member_event } => {
                let Some(client) = get_client() else { continue };
                let _join_date_task = Handle::current().spawn(user_join_date::fetch_user_join_date(client, room_id, member_event));
            },

            MatrixRequest::GetUserMessages { room_id, user_id, fetch_id, stop } => {
                let Some(client) = get_client() else { continue };
                let _fetch_task = Handle::current().spawn(moderation::fetch_user_messages(client, room_id, user_id, fetch_id, stop));
            },

            MatrixRequest::GetEditHistory { room_id, event_id, fetch_id } => {
                let Some(client) = get_client() else { continue };
                let _fetch_task = Handle::current().spawn(
                    crate::home::edit_history_modal::fetch_edit_history(client, room_id, event_id, fetch_id)
                );
            },

            MatrixRequest::RemoveUserMessages { room_id, messages, reason, stop } => {
                let Some(client) = get_client() else { continue };
                let _remove_task = Handle::current().spawn(moderation::remove_user_messages(client, room_id, messages, reason, stop));
            },

            MatrixRequest::RetrySend { timeline_kind, timeline_event_id } => {
                let Some(timeline) = get_timeline(&timeline_kind) else {
                    log!("BUG: {timeline_kind} not found for retry send request");
                    continue;
                };

                let _retry_task = Handle::current().spawn(async move {
                    let items = timeline.items().await;
                    let event_tl_item = items.iter().rev()
                        .find_map(|item| item.as_event().filter(|ev| ev.identifier() == timeline_event_id));
                    let send_handle = match event_tl_item.map(|ev| (ev, ev.send_state())) {
                        Some((ev, Some(EventSendState::SendingFailed { .. }))) => ev.local_echo_send_handle(),
                        Some((_, Some(EventSendState::NotSentYet { .. }))) => {
                            enqueue_popup_notification("This message is already being sent.", PopupKind::Info, Some(5.0));
                            return;
                        }
                        _ => None,
                    };
                    let Some(send_handle) = send_handle else {
                        enqueue_popup_notification("This message was already sent.", PopupKind::Info, Some(5.0));
                        return;
                    };
                    if let Err(e) = send_handle.unwedge().await {
                        error!("Failed to retry sending{timeline_event_id:?} in {timeline_kind}: {e:?}");
                        enqueue_popup_notification(
                            format!("Couldn't retry sending: {}", stringify_timeline_send_error(&e.into())),
                            PopupKind::Error,
                            Some(8.0),
                        );
                        return;
                    }
                    // We still need to re-enable the send queue, since `unwedge()` doesn't do that itself
                    timeline.room().send_queue().set_enabled(true);
                    if is_offline() {
                        enqueue_popup_notification(
                            "You're offline. This message will be re-sent automatically when you're back online.",
                            PopupKind::Warning,
                            Some(7.0),
                        );
                    }
                    SignalToUI::set_ui_signal();
                });
            },

            MatrixRequest::PinEvent { room_id, event_id, pin } => {
                let Some(room) = get_client().and_then(|client| client.get_room(&room_id)) else {
                    error!("Room {room_id} not found for pin event request");
                    continue;
                };
                let changes = if pin { PinChanges::pin(event_id) } else { PinChanges::unpin(vec![event_id]) };
                submit_room_actions(&executor, &room, vec![RoomAction::ChangePins(changes)]);
            }

            MatrixRequest::UnpinAllEvents { room_id } => {
                let Some(room) = get_client().and_then(|client| client.get_room(&room_id)) else {
                    error!("Room {room_id} not found for unpin all events request");
                    continue;
                };
                // If someone pins another message before this gets sent, that one stays pinned.
                let changes = PinChanges::unpin(room.pinned_event_ids().unwrap_or_default());
                submit_room_actions(&executor, &room, vec![RoomAction::ChangePins(changes)]);
            }

            MatrixRequest::GetUrlPreview { url, on_fetched, destination, update_sender } => {
                let _fetch_url_preview_task = Handle::current().spawn(async move {
                    let result: Result<LinkPreviewData, UrlPreviewError> = async {
                        let client = get_client().ok_or(UrlPreviewError::ClientNotAvailable)?;
                        let request = get_media_preview::v1::Request::new(url);
                        // The server can fail to preview a link forever (e.g., one that can't be reached),
                        // so we only retry a few times rather than leave its preview loading.
                        let response = client.send(request)
                            .with_request_config(client.request_config().retry_limit(3))
                            .await
                            .map_err(UrlPreviewError::Request)?;
                        match response.data {
                            Some(raw) => serde_json::from_str::<LinkPreviewData>(raw.get())
                                .map_err(UrlPreviewError::Json),
                            None => Ok(LinkPreviewData::default()),
                        }
                    }.await;

                    on_fetched(destination, result, update_sender);
                    SignalToUI::set_ui_signal();
                });
            }

            MatrixRequest::DownloadMedia { media_source, filename, on_download_result } => {
                use crate::shared::attachment_download::{enqueue_already_downloading_notification, MediaDownloadResult};
            
                // Note: in this code block, we always want to call `on_download_result` with any error.

                let Some(client) = get_client() else {
                    on_download_result(MediaDownloadResult::Failed("you've been logged out.".into()));
                    continue;
                };
                let mxc_uri = media_source_mxc(&media_source).clone();
                // Only allow a given MxcUri to be downloaded once at a time.
                if download_tasks.lock().unwrap().contains_key(&mxc_uri) {
                    enqueue_already_downloading_notification();
                    on_download_result(MediaDownloadResult::Cancelled);
                    continue;
                }
                let (abort_handle, abort_registration) = futures_util::future::AbortHandle::new_pair();
                let download_tasks2 = download_tasks.clone();
                let mxc_uri2 = mxc_uri.clone();
                let download_future = async move {
                    let media_request = MediaRequestParameters {
                        source: media_source,
                        format: matrix_sdk::media::MediaFormat::File,
                    };
                    let res = match client.media().get_media_content(&media_request, true).await {
                            Ok(bytes) => {
                                log!("Downloaded attachment {filename:?} ({} bytes) to memory", bytes.len());
                                Ok(bytes)
                            }
                            Err(e) => {
                                error!("Failed to fetch media content for attachment {filename:?}: {e:?}");
                                Err(stringify_download_error(&e))
                            }
                        };
                    if let Some(active) = download_tasks2.lock().unwrap().remove(&mxc_uri2) {
                        (active.on_download_result)(match res {
                            Ok(bytes) => MediaDownloadResult::Downloaded(bytes),
                            Err(e) => MediaDownloadResult::Failed(e),
                        });
                    }
                };
                
                let download_tasks3 = download_tasks.clone();
                let mxc_uri3 = mxc_uri.clone();
                download_tasks.lock().unwrap().insert(
                    mxc_uri,
                    ActiveDownload { abort_handle, on_download_result },
                );
                Handle::current().spawn(async move {
                    if Abortable::new(download_future, abort_registration).await.is_err() {
                        if let Some(active) = download_tasks3.lock().unwrap().remove(&mxc_uri3) {
                            (active.on_download_result)(MediaDownloadResult::Cancelled);
                        }
                    }
                });
            }

            MatrixRequest::CancelDownload(mxc) => {
                if let Some(active) = download_tasks.lock().unwrap().get(&mxc) {
                    active.abort_handle.abort();
                }
            }

        }
    }

    error!("matrix_worker_task task ended unexpectedly");
    bail!("matrix_worker_task task ended unexpectedly")
}

/// Has what the user did in the given room count right away, and tells their homeserver about it, even if that takes a while.
fn submit_room_actions(executor: &ExecutorSender, room: &Room, actions: Vec<RoomAction>) {
    let (user_id, room_id) = (room.own_user_id().to_owned(), room.room_id().to_owned());
    let _ = executor.send(ExecutorRequest::RoomActions { user_id, room_id, actions });
}

/// Builds the receipts that mark a room as read up to `event_id`:
/// the fully-read marker, plus a public or private read receipt as `receipt_type` says.
pub(crate) fn build_read_receipts(event_id: OwnedEventId, receipt_type: &ReceiptType) -> Receipts {
    let receipts = Receipts::new().fully_read_marker(event_id.clone());
    if matches!(receipt_type, ReceiptType::ReadPrivate) {
        receipts.private_read_receipt(event_id)
    } else {
        receipts.public_read_receipt(event_id)
    }
}


/// Returns the global Tokio runtime, creating it on first use.
pub(crate) fn get_or_create_tokio_runtime() -> &'static tokio::runtime::Runtime {
    /// The single global Tokio runtime that is used by all async tasks.
    static TOKIO_RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(||
        tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime")
    );

    &TOKIO_RUNTIME
}

/// The sender used by [`submit_async_request`] to send requests to the async worker thread.
/// Currently there is only one, but it can be cloned if we need more concurrent senders.
static REQUEST_SENDER: Mutex<Option<UnboundedSender<MatrixRequest>>> = Mutex::new(None);

/// A client built ahead of time for the homeserver typed into the login screen,
/// so a browser login can start the moment the user clicks the login button.
struct PrebuiltLoginClient {
    /// The raw text of the homeserver textinput; empty means the default homeserver.
    homeserver: String,
    client: Client,
    client_session: ClientSessionPersisted,
}

static PREBUILT_LOGIN_CLIENT: tokio::sync::Mutex<Option<PrebuiltLoginClient>> =
    tokio::sync::Mutex::const_new(None);

/// Blocks the current thread until the given future completes.
///
/// ## Warning
/// This should be used with caution, especially on the main UI thread,
/// as blocking a thread prevents it from handling other events or running other tasks.
pub fn block_on_async_with_timeout<T>(
    timeout: Option<Duration>,
    async_future: impl Future<Output = T>,
) -> Result<T, Elapsed> {
    let rt = get_or_create_tokio_runtime().handle().clone();

    if let Some(timeout) = timeout {
        rt.block_on(async {
            tokio::time::timeout(timeout, async_future).await
        })
    } else {
        Ok(rt.block_on(async_future))
    }
}


/// Starts the Matrix core (the tokio runtime, session restore, the send queue) if it isn't running yet.
///
/// Safe to call from any thread, with or without a UI. Returns a handle to the Tokio runtime.
pub fn start_matrix_core() -> Handle {
    let rt = get_or_create_tokio_runtime().handle().clone();
    // Holding this lock while we start the core means that a concurrent caller can't start a second one,
    // and requests submitted before the worker task starts just wait in the channel.
    let mut request_sender = REQUEST_SENDER.lock().unwrap();
    if request_sender.is_none() {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel::<MatrixRequest>();
        *request_sender = Some(sender);
        // Spawn the main async task that drives the Matrix client SDK
        // and monitors the related background tasks.
        rt.spawn(start_matrix_client_login_and_sync(rt.clone(), receiver));
    }
    rt
}

/// The UI's entry point: starts the Matrix core, or attaches this UI to the one that's already running.
///
/// Returns a handle to the Tokio runtime that is used to run async background tasks.
pub fn start_matrix_tokio() -> Result<Handle> {
    let rt = start_matrix_core();
    // So far, sync may have run only for pushes, or an earlier UI stopped it when it went away.
    HAS_UI_STARTED.store(true, Ordering::Release);
    set_sync_service_desired_running(true, "UI started");
    submit_async_request(MatrixRequest::AttachUi);
    Ok(rt)
}


/// A tokio::watch channel sender for sending requests from the RoomScreen UI widget
/// to the corresponding background async task for that room (its `timeline_subscriber_handler`).
pub type TimelineRequestSender = watch::Sender<TimelineRequest>;

/// Details of current requests that the RoomScreen UI has made of the background timeline subscriber task.
pub struct TimelineRequest {
    /// Pending backwards-pagination-until-event requests (jump to a specific event).
    pub backwards_paginate: Vec<BackwardsPaginateUntilEventRequest>,
    /// Whether this timeline is currently open in the UI.
    ///
    /// Ordinary item updates are saved while it's closed and sent as one catch-up update
    /// when it reopens. Pagination still sends its item snapshot and result while closed.
    pub is_timeline_open: bool,
    /// Page requests waiting for the subscriber, combined by direction and largest page size.
    ///
    /// A watch channel can combine several notifications into one. Keeping the requests
    /// in its value lets the subscriber take them all when it next wakes up.
    pending_pagination: Vec<TimelinePaginationRequest>,
}

/// The direction and size of a page requested from a timeline.
#[derive(Clone, Copy, Debug)]
struct TimelinePaginationRequest {
    /// The event limit passed to the SDK; filtering may leave fewer visible items.
    num_events: u16,
    /// Whether to load older or newer events relative to the timeline's current history.
    direction: PaginationDirection,
}

/// Queues a page request, combining requests in the same direction using the largest size.
///
/// Requests in different directions stay separate and keep their queue order.
fn enqueue_pagination(pending: &mut Vec<TimelinePaginationRequest>, request: TimelinePaginationRequest) {
    if let Some(existing) = pending.iter_mut().find(|existing| existing.direction == request.direction) {
        existing.num_events = existing.num_events.max(request.num_events);
    } else {
        pending.push(request);
    }
}

/// Batched changes to timeline items, from either the initial or a replacement SDK subscription.
type TimelineItemsStream = std::pin::Pin<Box<dyn futures_util::Stream<Item = Vec<VectorDiff<Arc<TimelineItem>>>> + Send>>;

/// A page result paired with the SDK's current items and their next updates.
///
/// The items include the changes the SDK has applied so far. The new subscription starts
/// after those items, so we replace the old subscription when we install this snapshot.
struct TimelinePaginationPage {
    /// Whether pagination reached the requested end of the history, or why it failed.
    result: Result<bool, matrix_sdk_ui::timeline::Error>,
    /// The complete current item list, including any changes applied before a pagination error.
    items: Vector<Arc<TimelineItem>>,
    /// Changes after `items`; applying the old stream here could replay changes twice.
    subscription: TimelineItemsStream,
}

/// A pagination call that returns its result, item snapshot, and replacement subscription together.
type TimelinePaginationFuture = std::pin::Pin<Box<dyn Future<Output = TimelinePaginationPage> + Send>>;

/// The one page currently being loaded by a timeline's subscriber.
///
/// Keeping the future here lets the subscriber handle item updates and new requests
/// while the SDK loads the page.
struct TimelinePaginationOperation {
    /// The direction and page size, used to check whether this page covers a later request.
    request: TimelinePaginationRequest,
    /// The SDK call being polled by the subscriber until the page and its items are ready.
    future: TimelinePaginationFuture,
}

impl TimelinePaginationOperation {
    /// Builds a page operation using the SDK API that also returns the items and subscription.
    ///
    /// The SDK call starts when the subscriber polls the stored future.
    fn new(timeline: Arc<Timeline>, request: TimelinePaginationRequest) -> Self {
        Self {
            request,
            future: Box::pin(async move {
                match request.direction {
                    PaginationDirection::Backwards => {
                        let (result, items, subscription) = timeline.paginate_backwards_with_subscription(request.num_events).await;
                        TimelinePaginationPage { result, items, subscription: Box::pin(subscription) }
                    }
                    PaginationDirection::Forwards => {
                        let (result, items, subscription) = timeline.paginate_forwards_with_subscription(request.num_events).await;
                        TimelinePaginationPage { result, items, subscription: Box::pin(subscription) }
                    }
                }
            }),
        }
    }

    /// Whether this active page can also satisfy a request received before it is delivered.
    ///
    /// The direction must match, and the active page must request at least as many events.
    fn covers(&self, request: TimelinePaginationRequest) -> bool {
        does_pagination_request_cover(self.request, request)
    }
}

/// Whether `active` has the same direction and at least the event limit requested by `request`.
fn does_pagination_request_cover(active: TimelinePaginationRequest, request: TimelinePaginationRequest) -> bool {
    active.direction == request.direction && active.num_events >= request.num_events
}

/// The return type for [`take_timeline_endpoints()`].
///
/// This primarily contains endpoints for channels of communication
/// between the timeline UI (`RoomScreen`] and the background worker tasks.
/// If the relevant room was tombstoned, this also includes info about its successor room.
pub struct TimelineEndpoints {
    pub update_sender: crossbeam_channel::Sender<TimelineUpdate>,
    pub update_receiver: crossbeam_channel::Receiver<TimelineUpdate>,
    pub request_sender: TimelineRequestSender,
    pub successor_room: Option<SuccessorRoom>,
    pub is_encrypted: bool,
}

/// The state of a timeline's background subscriber task.
///
/// For efficiency's sake, tasks aren't spawned until the timeline is opened or paginated.
enum TimelineSubscriber {
    /// The timeline hasn't been opened or paginated yet, so its subscriber task isn't running.
    NotStarted {
        request_receiver: watch::Receiver<TimelineRequest>,
    },
    /// The timeline's background subscriber task is running.
    Running(JoinHandle<()>),
}

/// Info about a timeline for a joined room or a thread in a joined room.
struct PerTimelineDetails {
    /// A shared reference to a room's main timeline or thread's timeline of events.
    timeline: Arc<Timeline>,
    /// A clone-able sender for updates to this timeline.
    timeline_update_sender: crossbeam_channel::Sender<TimelineUpdate>,
    /// Sends page requests to the subscriber through the same watch channel used by the UI.
    ///
    /// Keeping a clone here lets the backend request pages before the UI takes its endpoints.
    timeline_request_sender: TimelineRequestSender,
    /// A tuple of two separate channel endpoints that can only be taken *once* by the main UI thread:
    /// 1. The single receiver that can receive updates from this timeline.
    ///    * When a new room is joined (or a thread is opened), an unbounded crossbeam channel will be created
    ///      and its sender given to a background task (the `timeline_subscriber_handler()`)
    ///      that enqueues timeline updates as it receives timeline vector diffs from the server.
    ///    * The UI thread can take ownership of this update receiver in order to receive updates
    ///      to this room or thread timeline, but only one receiver can exist at a time.
    /// 2. The sender that can send requests to the background timeline subscriber handler,
    ///    e.g., to watch for a specific event to be prepended to the timeline (via back pagination).
    timeline_singleton_endpoints: Option<(
        crossbeam_channel::Receiver<TimelineUpdate>,
        TimelineRequestSender,
    )>,
    /// The backend subscriber task that handles updates to this timeline and sends them to the UI.
    timeline_subscriber: TimelineSubscriber,
}
impl PerTimelineDetails {
    /// Starts the background subscriber task for this timeline, if one wasn't already running.
    fn ensure_subscriber_started(&mut self) {
        let request_receiver = match &self.timeline_subscriber {
            TimelineSubscriber::NotStarted { request_receiver } => request_receiver.clone(),
            TimelineSubscriber::Running(_) => return,
        };
        // this fn might be called from a regular OS thread with no async context, so don't use `Handle::spawn()`
        let task = get_or_create_tokio_runtime().spawn(timeline_subscriber_handler(
            self.timeline.clone(),
            self.timeline_update_sender.clone(),
            self.timeline_request_sender.clone(),
            request_receiver,
            // a thread timeline will already have spawned its subscriber task at creation,
            // so we can only reach this point for a main room timeline.
            None,
        ));
        self.timeline_subscriber = TimelineSubscriber::Running(task);
    }
}
impl Drop for PerTimelineDetails {
    fn drop(&mut self) {
        if let TimelineSubscriber::Running(task) = &self.timeline_subscriber {
            task.abort();
        }
    }
}

struct JoinedRoomDetails {
    /// The room ID of this joined room.
    room_id: OwnedRoomId,
    /// Details about the main timeline for this room.
    main_timeline: PerTimelineDetails,
    /// Thread-focused timelines for this room, keyed by thread root event ID.
    thread_timelines: HashMap<OwnedEventId, PerTimelineDetails>,
    /// The set of thread timelines currently being created, to avoid duplicate in-flight work.
    pending_thread_timelines: HashSet<OwnedEventId>,
    /// A drop guard for the event handler that represents a subscription to typing notices for this room.
    typing_notice_subscriber: Option<EventHandlerDropGuard>,
    /// The task that watches this room's pinned messages while any list shows them (or saved them).
    pinned_messages_subscriber: Option<RoomDataSubscriber>,
    /// The task that watches this room's threads while any list shows them (or saved them).
    threads_list_subscriber: Option<RoomDataSubscriber<Arc<Notify>>>,
    /// The task that watches this room's info while any room info pane shows it (or saved it).
    room_info_subscriber: Option<RoomDataSubscriber<UnboundedSender<Option<RoomNotificationMode>>>>,
    /// The task that watches for this room's members' identity resets while this room is shown.
    identity_resets_subscriber: Option<JoinHandle<()>>,
    /// The task that keeps this room's preview in the rooms list up to date while its latest event stays the same.
    latest_event_updater: Option<JoinHandle<()>>,
}
impl Drop for JoinedRoomDetails {
    fn drop(&mut self) {
        log!("Dropping JoinedRoomDetails for room {}", self.room_id);
        // main_timeline and each thread_timelines entry abort their own task via
        // PerTimelineDetails::Drop, so just tear down the room-level subscriptions here.
        drop(self.typing_notice_subscriber.take());
        drop(self.pinned_messages_subscriber.take());
        drop(self.threads_list_subscriber.take());
        drop(self.room_info_subscriber.take());
        if let Some(task) = self.identity_resets_subscriber.take() {
            task.abort();
        }
        if let Some(task) = self.latest_event_updater.take() {
            task.abort();
        }
    }
}
impl JoinedRoomDetails {
    /// Returns the details of this room's main timeline and all of its thread timelines.
    fn all_timelines(&self) -> impl Iterator<Item = &PerTimelineDetails> {
        std::iter::once(&self.main_timeline).chain(self.thread_timelines.values())
    }

    /// Returns the update senders for this room's main timeline and all of its thread timelines.
    fn all_timeline_update_senders(&self) -> Vec<crossbeam_channel::Sender<TimelineUpdate>> {
        self.all_timelines()
            .map(|d| d.timeline_update_sender.clone())
            .collect()
    }
}

/// Asks every timeline to re-check the encryption info of messages sent by the given users
/// (or by anyone, if `None`), so that those messages show their senders' current verification state.
pub async fn refresh_encryption_info_of_messages(senders: Option<&[OwnedUserId]>) {
    let timelines: Vec<Arc<Timeline>> = ALL_JOINED_ROOMS.lock().unwrap()
        .values()
        .flat_map(JoinedRoomDetails::all_timelines)
        .map(|details| details.timeline.clone())
        .collect();
    for timeline in timelines {
        let session_ids: Vec<String> = timeline.items().await
            .iter()
            .filter_map(|item| item.as_event())
            .filter(|event| senders.is_none_or(|senders| senders.iter().any(|s| s == event.sender())))
            .filter_map(|event| event.encryption_info()?.session_id().map(ToOwned::to_owned))
            .collect();
        if !session_ids.is_empty() {
            timeline.retry_decryption(session_ids).await;
        }
    }
}


/// A const-compatible hasher, used for `static` items containing `HashMap`s or `HashSet`s.
type ConstHasher = FxBuildHasher;

/// Information about all joined rooms that our client currently know about.
/// We use a `HashMap` for O(1) lookups, as this is accessed frequently (e.g. every timeline update).
static ALL_JOINED_ROOMS: Mutex<HashMap<OwnedRoomId, JoinedRoomDetails, ConstHasher>> = Mutex::new(HashMap::with_hasher(FxBuildHasher));

/// The diagnostic info gathered upon a [`MatrixRequest::GetRoomDiagnostics`] request.
///
/// This is *NOT* a widget action.
#[derive(Debug)]
pub struct RoomDiagnosticsReady {
    pub text: String,
}

/// Tells any RoomScreen showing this room that its backend timeline was recreated,
/// so it needs to take and use the new channel endpoints.
///
/// This is *NOT* a widget action.
#[derive(Debug)]
pub struct TimelineEndpointsRecreated {
    pub room_id: OwnedRoomId,
}

/// A [`MatrixRequest::LoadOutdatedRoom`] request's room didn't get loaded and won't be,
/// e.g., because we're not in that room.
///
/// This is *NOT* a widget action.
#[derive(Debug)]
pub struct OutdatedRoomNotLoaded {
    pub room_id: OwnedRoomId,
}

/// Returns the timeline and timeline update sender for the given joined room/thread timeline.
fn get_per_timeline_details<'a>(
    all_joined_rooms: &'a mut HashMap<OwnedRoomId, JoinedRoomDetails, ConstHasher>,
    kind: &TimelineKind,
) -> Option<&'a mut PerTimelineDetails> {
    let room_info = all_joined_rooms.get_mut(kind.room_id())?;
    match kind {
        TimelineKind::MainRoom { .. } => Some(&mut room_info.main_timeline),
        TimelineKind::Thread { thread_root_event_id, .. } => room_info.thread_timelines.get_mut(thread_root_event_id),
    }
}

/// Obtains the lock on `ALL_JOINED_ROOMS` and returns the timeline for the given timeline kind.
fn get_timeline(kind: &TimelineKind) -> Option<Arc<Timeline>> {
    get_per_timeline_details(ALL_JOINED_ROOMS.lock().unwrap().deref_mut(), kind)
        .map(|details| details.timeline.clone())
}

/// Returns what the user was doing with their vote in a poll, as in "Couldn't send your vote".
///
/// `takes_back` is whether the vote was for no answers, which takes back their earlier vote.
pub(crate) fn vote_action_text(takes_back: bool) -> &'static str {
    if takes_back { "take back your vote" } else { "send your vote" }
}

/// Tells every timeline of the given room how the user's vote in the given poll is going.
pub(crate) fn update_poll_vote_in_room(room_id: &RoomId, poll_start_event_id: &OwnedEventId, vote: &ChosenPollVote) {
    let senders = ALL_JOINED_ROOMS.lock().unwrap().get(room_id)
        .map(|room_info| room_info.all_timeline_update_senders())
        .unwrap_or_default();
    for sender in senders {
        let _ = sender.send(TimelineUpdate::PollVote {
            poll_start_event_id: poll_start_event_id.clone(),
            vote: vote.clone(),
        });
    }
    SignalToUI::set_ui_signal();
}

/// Edits the given poll, unless it has ended, or `only_if_no_other_votes` and other people have voted in it.
///
/// An edit can clear people's votes or change what they mean. The poll editor asks the user to confirm that
/// if other people had voted when it opened, but votes can also arrive while the user is editing the poll.
/// Then we don't send an edit that would affect those votes, so that the poll editor can tell the user about them.
async fn edit_poll(
    timeline: &Timeline,
    timeline_event_item_id: &TimelineEventItemId,
    fallback_text: String,
    poll: UnstablePollStartContentBlock,
    only_if_no_other_votes: bool,
) -> Result<(), PollEditError> {
    // Only a poll that has been sent can be edited, since we need its event ID to look it up.
    let TimelineEventItemId::EventId(event_id) = timeline_event_item_id else {
        return Err(PollEditError::Failed("the poll hasn't been sent yet.".into()));
    };
    let Some(item) = timeline.item_by_event_id(event_id).await else {
        return Err(PollEditError::Failed("the poll couldn't be found.".into()));
    };
    let Some(poll_state) = item.content().as_poll() else {
        return Err(PollEditError::Failed("that message isn't a poll.".into()));
    };
    let results = poll_state.results();
    if results.end_time.is_some() {
        return Err(PollEditError::Ended);
    }
    let voters = PollVoters::new(&results, timeline.room().own_user_id());
    if only_if_no_other_votes && voters.others > 0 {
        return Err(PollEditError::GotVotes(voters));
    }
    let edited_content = EditedContent::PollStart { fallback_text, new_content: poll };
    timeline.edit(timeline_event_item_id, edited_content).await
        .map_err(|e| PollEditError::Failed(stringify_timeline_send_error(&e).into()))
}

/// Edits the given message.
///
/// The user might have started this edit a while ago, so if the message was already sent,
/// this doesn't need it to still be in the timeline.
async fn edit_message(
    timeline: &Timeline,
    timeline_event_item_id: &TimelineEventItemId,
    new_content: EditedContent,
) -> Result<(), matrix_sdk_ui::timeline::Error> {
    let TimelineEventItemId::EventId(event_id) = timeline_event_item_id else {
        return timeline.edit(timeline_event_item_id, new_content).await;
    };
    let edit = timeline.room().make_edit_event(event_id, new_content).await.map_err(EditError::RoomError)?;
    timeline.send(edit).await?;
    Ok(())
}

/// Obtains the lock on `ALL_JOINED_ROOMS` and returns the timeline and timeline update sender for the given timeline kind.
pub(crate) fn get_timeline_and_sender(kind: &TimelineKind) -> Option<(Arc<Timeline>, crossbeam_channel::Sender<TimelineUpdate>)> {
    get_per_timeline_details(ALL_JOINED_ROOMS.lock().unwrap().deref_mut(), kind)
        .map(|details| (details.timeline.clone(), details.timeline_update_sender.clone()))
}

/// Obtains the lock on `ALL_JOINED_ROOMS` and returns the main timeline for the given room.
fn get_room_timeline(room_id: &RoomId) -> Option<Arc<Timeline>> {
    ALL_JOINED_ROOMS.lock().unwrap()
        .get(room_id)
        .map(|jrd| jrd.main_timeline.timeline.clone())
}

/// The logged-in Matrix client, which can be freely and cheaply cloned.
static CLIENT: Mutex<Option<Client>> = Mutex::new(None);

pub fn get_client() -> Option<Client> {
    CLIENT.lock().unwrap().clone()
}

/// Returns the user ID of the currently logged-in user, if any.
pub fn current_user_id() -> Option<OwnedUserId> {
    CLIENT.lock().unwrap().as_ref().and_then(|c|
        c.session_meta().map(|m| m.user_id.clone())
    )
}

/// The display name of the currently-logged-in user, if any.
static OWN_DISPLAY_NAME: Mutex<Option<String>> = Mutex::new(None);

/// Returns the display name of the currently logged-in user, if any.
/// Fetches and caches it if not yet known.
async fn own_display_name(client: &Client) -> Option<String> {
    if let Some(name) = OWN_DISPLAY_NAME.lock().unwrap().clone() {
        return Some(name);
    }
    let fetched = client.account().get_display_name().await.ok().flatten();
    if fetched.is_some() {
        *OWN_DISPLAY_NAME.lock().unwrap() = fetched.clone();
    }
    fetched
}

/// The singleton sync service.
static SYNC_SERVICE: Mutex<Option<Arc<SyncService>>> = Mutex::new(None);
/// Whether the UI wants sync running, which it doesn't while it's in the background.
static SYNC_SERVICE_DESIRED_RUNNING: AtomicBool = AtomicBool::new(true);
/// Whether a UI started in this process; until one does, only pushes run the sync service.
/// It lives with the other sync lifecycle statics, which the UI thread and the Matrix tasks share.
static HAS_UI_STARTED: AtomicBool = AtomicBool::new(false);
/// How many pushes are keeping the sync service running, see [`BackgroundSyncHold`].
/// A static because the UI thread's synchronous start and stop calls read it next to `SYNC_SERVICE_DESIRED_RUNNING`.
static NUM_BACKGROUND_SYNC_HOLDS: AtomicUsize = AtomicUsize::new(0);
static SYNC_SERVICE_ASSUMED_RUNNING: AtomicBool = AtomicBool::new(false);
static SYNC_SERVICE_LIFECYCLE_LOCK: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));
/// When sync last started or got a response. The `Instant` stands still while the device sleeps, except on Windows.
static LAST_SYNC_TIME: Mutex<Option<(SystemTime, Instant)>> = Mutex::new(None);

/// Set to `true` when the access token has been rejected by the homeserver,
/// signaling the main task to tear down the current session and wait for re-login.
static TOKEN_EXPIRED: AtomicBool = AtomicBool::new(false);

/// Whether the sync service currently reports the homeserver as unreachable.
static IS_OFFLINE: AtomicBool = AtomicBool::new(false);

pub fn is_offline() -> bool {
    IS_OFFLINE.load(Ordering::Acquire)
}

/// Notifies the main monitoring loop to wake up and check `TOKEN_EXPIRED`.
static TOKEN_EXPIRED_NOTIFY: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Wakes the monitoring loop on logout, see `is_logout_in_progress()`.
static LOGOUT_NOTIFY: LazyLock<Notify> = LazyLock::new(Notify::new);


/// Get a reference to the current sync service, if available.
pub fn get_sync_service() -> Option<Arc<SyncService>> {
    SYNC_SERVICE.lock().ok()?.as_ref().cloned()
}

/// If the given request failed because we're offline, this waits until it's worth trying again and returns `true`.
///
/// The user may have logged out by then, so callers should check that before they try again.
pub async fn wait_to_retry_if_offline(request_error: &matrix_sdk::Error) -> bool {
    /// How long we wait if syncing still seems to work.
    const RETRY_DELAY: Duration = Duration::from_secs(5);

    let matrix_sdk::Error::Http(http_error) = request_error else { return false };
    let mut http_error = &**http_error;
    // The SDK wraps an error that it already got before and returns again.
    while let HttpError::Cached(cached) = http_error {
        http_error = cached;
    }
    if !matches!(http_error, HttpError::Reqwest(_)) {
        return false;
    }

    // We don't hold on to the sync service, since its state updates only end once it's dropped upon logout.
    match get_sync_service().map(|sync_service| sync_service.state()) {
        Some(mut state) if !matches!(state.get(), sync_service::State::Running) => {
            while let Some(new_state) = state.next().await {
                if matches!(new_state, sync_service::State::Running) {
                    break;
                }
            }
        }
        _ => tokio::time::sleep(RETRY_DELAY).await,
    }
    true
}

pub fn sync_service_desired_running() -> bool {
    SYNC_SERVICE_DESIRED_RUNNING.load(Ordering::Acquire) || NUM_BACKGROUND_SYNC_HOLDS.load(Ordering::Acquire) > 0
}

/// Returns whether the sync service should run now: while a UI in the foreground wants it, or a push holds it.
fn should_sync_service_run() -> bool {
    is_foreground_sync_desired() || NUM_BACKGROUND_SYNC_HOLDS.load(Ordering::Acquire) > 0
}

/// Returns whether a UI wants sync running, which then brings in whatever a push is about.
pub fn is_foreground_sync_desired() -> bool {
    HAS_UI_STARTED.load(Ordering::Acquire) && SYNC_SERVICE_DESIRED_RUNNING.load(Ordering::Acquire)
}

pub fn set_sync_service_desired_running(running: bool, reason: &'static str) {
    SYNC_SERVICE_DESIRED_RUNNING.store(running, Ordering::Release);
    if running {
        resume_database_writes();
    }
    request_sync_service_lifecycle(reason);
}

/// Starts or stops the sync service in the background, unless it's already how it should be.
///
/// Without a sync service there's nothing to do, since whoever sets one up applies this state then.
fn request_sync_service_lifecycle(reason: &'static str) {
    let should_run = should_sync_service_run();
    if get_sync_service().is_none() { return }
    if SYNC_SERVICE_ASSUMED_RUNNING.load(Ordering::Acquire) == should_run {
        log!(
            "Matrix sync service already {}; skipping lifecycle request ({reason}).",
            if should_run { "running" } else { "stopped" }
        );
        return;
    }

    get_or_create_tokio_runtime().spawn(apply_sync_service_desired_state(reason));
}

/// Keeps the sync service running while it lives, even without a UI or while the UI is in the background,
/// so the event a push is about can come in.
pub struct BackgroundSyncHold {
    reason: &'static str,
}

impl BackgroundSyncHold {
    pub fn new(reason: &'static str) -> Self {
        NUM_BACKGROUND_SYNC_HOLDS.fetch_add(1, Ordering::AcqRel);
        request_sync_service_lifecycle(reason);
        Self { reason }
    }
}

impl Drop for BackgroundSyncHold {
    fn drop(&mut self) {
        NUM_BACKGROUND_SYNC_HOLDS.fetch_sub(1, Ordering::AcqRel);
        request_sync_service_lifecycle(self.reason);
    }
}

pub(crate) async fn apply_sync_service_desired_state(reason: &'static str) {
    let _guard = SYNC_SERVICE_LIFECYCLE_LOCK.lock().await;
    loop {
        let desired = should_sync_service_run();
        if SYNC_SERVICE_ASSUMED_RUNNING.load(Ordering::Acquire) == desired {
            break;
        }

        let Some(sync_service) = get_sync_service() else {
            log!("Matrix sync service is not available while applying lifecycle request ({reason}).");
            break;
        };

        if desired {
            log!("Starting Matrix sync service after lifecycle request ({reason}).");
            sync_service.start().await;
            record_sync_time();
        } else {
            log!("Stopping Matrix sync service after lifecycle request ({reason}).");
            sync_service.stop().await;
        }
        SYNC_SERVICE_ASSUMED_RUNNING.store(desired, Ordering::Release);
    }
}

fn record_sync_time() {
    *LAST_SYNC_TIME.lock().unwrap() = Some((SystemTime::now(), Instant::now()));
}

/// Returns whether sync should be running, but the device slept since its last response, or the next one is long overdue.
fn is_sync_stuck() -> bool {
    /// Each request waits up to 30 seconds for something new, and has another 30 for the network.
    const MAX_REQUEST_DURATION: Duration = Duration::from_secs(60);
    /// Without any sleep, the two clocks only differ a little, e.g., after the OS corrected the time.
    const MIN_SLEEP_DURATION: Duration = Duration::from_secs(5);

    let Some((system_time, instant)) = *LAST_SYNC_TIME.lock().unwrap() else { return false };
    let elapsed = system_time.elapsed().unwrap_or_default();
    SYNC_SERVICE_ASSUMED_RUNNING.load(Ordering::Acquire)
        && (elapsed > MAX_REQUEST_DURATION || elapsed.saturating_sub(instant.elapsed()) > MIN_SLEEP_DURATION)
}

/// Restarts sync over new connections if it's stuck. Call this when a push comes in or the user comes back to Robrix.
///
/// After the device slept, its connections are likely dead. The HTTP client only notices that after up to 15 seconds,
/// or after a minute or two if the homeserver doesn't support HTTP/2.
pub fn restart_stuck_sync() {
    get_or_create_tokio_runtime().spawn(async {
        if !is_sync_stuck() { return }
        let Some(client) = get_client() else { return };
        if let Err(e) = client.http_client().renew_connections() {
            error!("Failed to renew the connections to the homeserver: {e}");
            return;
        }
        // Without a network yet, a restart would only tell the user that we're offline.
        // So this tries for about a minute, after which the old requests have timed out anyway.
        let request_config = RequestConfig::new().retry_limit(8).skip_auth();
        if client.fetch_server_versions(Some(request_config)).await.is_err() { return }

        let _guard = SYNC_SERVICE_LIFECYCLE_LOCK.lock().await;
        // It may have gotten a response in the meantime, so that its connection is fine after all.
        if !is_sync_stuck() || is_logout_in_progress() { return }
        let Some(sync_service) = get_sync_service() else { return };
        log!("Restarting Matrix sync service over new connections, since it was stuck.");
        sync_service.stop().await;
        sync_service.start().await;
        record_sync_time();
    });
}

pub fn stop_sync_service_for_shutdown(timeout: Duration) -> Result<(), Elapsed> {
    // On mobile, sync was already told to stop when the app went to the background, so we don't wait for that here.
    // Android only closes the UI, and can't start the next one before this is done.
    if !SYNC_SERVICE_DESIRED_RUNNING.swap(false, Ordering::AcqRel) {
        return Ok(());
    }
    let Some(sync_service) = get_sync_service() else {
        SYNC_SERVICE_ASSUMED_RUNNING.store(false, Ordering::Release);
        return Ok(());
    };

    let result = block_on_async_with_timeout(Some(timeout), async move {
        let _guard = SYNC_SERVICE_LIFECYCLE_LOCK.lock().await;
        sync_service.stop().await;
    });
    if result.is_ok() {
        SYNC_SERVICE_ASSUMED_RUNNING.store(false, Ordering::Release);
    }
    result
}

/// The list of users that the current user has chosen to block.
/// Ideally we shouldn't have to maintain this list ourselves,
/// but the Matrix SDK doesn't currently properly maintain the list of blocked users.
static BLOCKED_USERS: Mutex<HashSet<OwnedUserId, ConstHasher>> = Mutex::new(HashSet::with_hasher(FxBuildHasher));

/// Returns a sorted list of the currently blocked users.
#[doc(alias("ignored"))]
pub fn get_blocked_users() -> Vec<OwnedUserId> {
    let mut users: Vec<_> = BLOCKED_USERS.lock().unwrap().iter().cloned().collect();
    users.sort_unstable();
    users
}

/// Returns whether the given user ID is currently blocked.
#[doc(alias("ignored"))]
pub fn is_user_blocked(user_id: &UserId) -> bool {
    BLOCKED_USERS.lock().unwrap().contains(user_id)
}


/// Returns three channel endpoints related to the timeline for the given joined room or thread.
///
/// 1. A timeline update sender.
/// 2. The timeline update receiver, which is a singleton, and can only be taken once.
/// 3. A `tokio::watch` sender that can be used to send requests to the timeline subscriber handler.
///
/// Spawns the background timeline subscriber async task if it didn't already exist.
///
/// This will only succeed once per room (or once per room thread),
/// as only a single channel receiver can exist.
pub fn take_timeline_endpoints(kind: &TimelineKind) -> Option<TimelineEndpoints> {
    let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
    let jrd = all_joined_rooms.get_mut(kind.room_id())?;
    let details = match kind {
        TimelineKind::MainRoom { .. } => &mut jrd.main_timeline,
        TimelineKind::Thread { thread_root_event_id, .. } => jrd.thread_timelines.get_mut(thread_root_event_id)?,
    };
    let (update_receiver, request_sender) = details.timeline_singleton_endpoints.take()?;
    details.ensure_subscriber_started();
    Some(TimelineEndpoints {
        update_sender: details.timeline_update_sender.clone(),
        update_receiver,
        request_sender,
        successor_room: details.timeline.room().successor_room(),
        is_encrypted: details.timeline.room().encryption_state().is_encrypted(),
    })
}

const DEFAULT_HOMESERVER: &str = "matrix.org";

/// Returns the homeserver name of a full user ID, e.g., `example.org` for `@alice:example.org`.
pub fn homeserver_of_user_id(user_id: &str) -> Option<String> {
    UserId::parse(user_id).ok().map(|user_id| user_id.server_name().to_string())
}

/// Attempts to transform the user's typed user ID into a full proper user ID.
///
/// For example, username `alice` with homeserver `matrix.org` will return `@alice:matrix.org`.
pub fn username_to_full_user_id(
    username: &str,
    homeserver: Option<&str>,
) -> Option<OwnedUserId> {
    username.try_into().ok().or_else(|| {
        let homeserver_url = homeserver.unwrap_or(DEFAULT_HOMESERVER);
        let user_id_str = if username.starts_with("@") {
            format!("{}:{}", username, homeserver_url)
        } else {
            format!("@{}:{}", username, homeserver_url)
        };
        user_id_str.as_str().try_into().ok()
    })
}


/// Info we store about a room received by the room list service.
///
/// This struct is necessary in order for us to track the previous state
/// of a room received from the room list service, so that we can
/// determine what room data has changed since the last update.
/// We can't just store the `matrix_sdk::Room` object itself,
/// because that is a shallow reference to an inner room object within
/// the room list service.
#[derive(Clone)]
struct RoomListServiceRoomInfo {
    room_id: OwnedRoomId,
    state: RoomState,
    is_direct: bool,
    /// The other user in this room, if it's a direct room with just one other user.
    dm_user_id: Option<OwnedUserId>,
    is_space: bool,
    has_create_event: bool,
    is_marked_unread: bool,
    is_tombstoned: bool,
    is_encrypted: bool,
    tags: Option<Tags>,
    user_power_levels: Option<UserPowerLevels>,
    latest_event_timestamp: Option<MilliSecondsSinceUnixEpoch>,
    /// Whether the latest event is a message of ours that hasn't been sent yet.
    latest_event_is_unsent: bool,
    num_unread_messages: u64,
    num_unread_mentions: u64,
    display_name: RoomDisplayName,
    room_avatar: RoomAvatar,
    canonical_alias: Option<OwnedRoomAliasId>,
    alt_aliases: Vec<OwnedRoomAliasId>,
    /// Only ever set for invited rooms.
    inviter_info: Option<InviterInfo>,
    /// Only ever set for invited rooms.
    topic: Option<RoomTopic>,
    /// Only ever set for invited rooms.
    join_rule: Option<JoinRuleSummary>,
    is_private: bool,
    /// Only ever set for joined rooms.
    media_rules: RoomMediaRules,
    num_joined_members: u64,
    num_invited_members: u64,
    /// Whether all of this room's members are fully available in the local store.
    members_synced: bool,
    room: matrix_sdk::Room,
}
impl RoomListServiceRoomInfo {
    async fn from_room(
        room: matrix_sdk::Room,
        current_user_id: &Option<OwnedUserId>,
        fetch_power_levels: bool,
    ) -> Self {
        // Parallelize fetching of independent room data.
        // Only joined rooms actually use tags, power levels, and media rules.
        let (is_direct, tags, display_name, user_power_levels, inviter_info, media_rules) = tokio::join!(
            room.is_direct(),
            async {
                if room.state() == RoomState::Joined { room.tags().await } else { Ok(None) }
            },
            room.display_name(),
            async {
                if !fetch_power_levels || room.state() != RoomState::Joined { return None; }
                let Some(user_id) = current_user_id else { return None; };
                UserPowerLevels::from_room(&room, user_id.deref()).await
            },
            async {
                if room.state() != RoomState::Invited { return None; }
                let invite = room.invite_details().await
                    .inspect_err(|e| warning!("Couldn't obtain who invited us to room {}: {e}", room.room_id()))
                    .ok()?;
                let inviter = invite.inviter;
                Some(InviterInfo {
                    display_name: inviter.as_ref().and_then(|m| m.display_name().map(str::to_owned)),
                    avatar_url: inviter.and_then(|m| m.avatar_url().map(ToOwned::to_owned)),
                    user_id: invite.inviter_id,
                })
            },
            async {
                if room.state() == RoomState::Joined { get_room_media_rules(&room).await } else { RoomMediaRules::default() }
            },
        );

        let is_invited = room.state() == RoomState::Invited;
        let is_direct = is_direct.unwrap_or(false);
        let dm_user_id = is_direct.then(|| room.direct_targets())
            .filter(|targets| targets.len() == 1)
            .and_then(|targets| targets.into_iter().next()?.into_user_id());
        let canonical_alias = room.canonical_alias();
        let alt_aliases = room.alt_aliases();
        let display_name = get_name_or_alias(display_name.ok(), canonical_alias.as_deref(), &alt_aliases);
        let room_avatar = RoomAvatar::new(
            &RoomNameId::new(display_name.clone(), room.room_id().to_owned(), room.is_space()),
            room.avatar_url(),
            &room.heroes().await,
        );
        Self {
            room_id: room.room_id().to_owned(),
            state: room.state(),
            is_direct,
            dm_user_id,
            is_space: room.is_space(),
            has_create_event: room.create_content().is_some(),
            is_marked_unread: room.is_marked_unread(),
            is_tombstoned: room.is_tombstoned(),
            is_encrypted: room.encryption_state().is_encrypted(),
            tags: tags.ok().flatten(),
            user_power_levels,
            latest_event_timestamp: room.latest_event_timestamp(),
            latest_event_is_unsent: room.latest_event_is_unsent(),
            num_unread_messages: room.num_unread_messages(),
            num_unread_mentions: get_num_unread_mentions(&room),
            display_name,
            room_avatar,
            canonical_alias,
            alt_aliases,
            inviter_info,
            topic: is_invited.then(|| RoomTopic::of_room(&room)).flatten(),
            join_rule: is_invited.then(|| room.join_rule().map(JoinRuleSummary::from)).flatten(),
            is_private: is_room_private(&room),
            media_rules,
            num_joined_members: room.joined_members_count(),
            num_invited_members: room.invited_members_count(),
            members_synced: room.are_members_synced(),
            room,
        }
    }

    async fn from_room_ref(
        room: &matrix_sdk::Room,
        current_user_id: &Option<OwnedUserId>,
        fetch_power_levels: bool,
    ) -> Self {
        Self::from_room(room.clone(), current_user_id, fetch_power_levels).await
    }
}

/// Aborts all handles in parallel, then awaits each so their Drop chain
/// (Arcs, channels, etc.) finishes before we move on.
async fn abort_and_await_handles(handles: &mut Vec<JoinHandle<()>>) {
    for h in handles.iter() {
        h.abort();
    }
    for h in handles.drain(..) {
        // Skip handles we've already consumed, as those would block forever.
        if !h.is_finished() {
            let _ = h.await;
        }
    }
}

/// The loops and subscribers that keep a UI up to date with the current session.
///
/// Each UI that attaches to this process gets its own, since a new UI starts out knowing nothing.
#[derive(Default)]
struct UiTasks {
    subscriber_task_handles: Vec<JoinHandle<()>>,
    room_list_service_task: Option<JoinHandle<Result<()>>>,
    space_service_task: Option<JoinHandle<Result<()>>>,
}
impl UiTasks {
    fn spawn(
        client: &Client,
        sync_service: &SyncService,
        e2ee_ready_sender: &watch::Sender<bool>,
        executor: &ExecutorSender,
        app_state_load: JoinHandle<()>,
    ) -> Self {
        let room_list_service = sync_service.room_list_service();
        // Set once we know which images and avatars are hidden, which the rooms list and spaces wait for.
        let (is_media_preview_config_loaded_sender, is_media_preview_config_loaded) = watch::channel(false);
        Self {
            subscriber_task_handles: vec![
                // Listen for changes to users' identities, e.g., after we verify someone.
                handle_user_identities_subscriber(client.clone()),
                // Listen for changes to users' devices, e.g., after someone logs in on a new device.
                handle_user_devices_subscriber(client.clone()),
                handle_recovery_state_subscriber(client.clone(), e2ee_ready_sender.subscribe()),
                // Listen for updates to the blocked user list.
                handle_blocked_user_list_subscriber(client.clone()),
                handle_recent_emojis_subscriber(client.clone()),
                handle_media_preview_config_subscriber(client.clone(), app_state_load, room_list_service.state(), is_media_preview_config_loaded_sender),
                handle_room_list_service_state_subscriber(room_list_service.state(), executor.clone()),
                Handle::current().spawn(leftover_rooms_handler(client.clone(), room_list_service.state())),
                handle_sync_service_state_subscriber(sync_service.state(), executor.clone()),
            ],
            room_list_service_task: Some(Handle::current().spawn(room_list_service_loop(room_list_service, is_media_preview_config_loaded.clone()))),
            space_service_task: Some(Handle::current().spawn(space_service_loop(client.clone(), is_media_preview_config_loaded))),
        }
    }

    async fn abort_and_await(&mut self) {
        abort_and_await_handles(&mut self.subscriber_task_handles).await;
        for task in [self.room_list_service_task.take(), self.space_service_task.take()].into_iter().flatten() {
            task.abort();
            let _ = task.await;
        }
    }
}

/// A push's request that the session sync, which it does even without a UI.
pub(crate) struct BackgroundSyncRequest {
    /// The account the push is for.
    pub user_id: OwnedUserId,
    /// The room of the event the push is about, which a sync without a UI subscribes to so the event comes in.
    pub room_id: Option<OwnedRoomId>,
    /// Gets the session's notifications task once sync is starting, or `None` if this session can't sync for the push.
    pub reply: oneshot::Sender<Option<NotificationsRequestSender>>,
}

/// Performs the Matrix client login or session restore, and then runs that session until it ends.
///
/// Its core (send queue, token refreshes) runs with or without a UI, but its UI phase (sync, rooms list, notifications) waits for one.
/// A push can start sync and notifications without a UI, which a UI that attaches later takes over.
async fn start_matrix_client_login_and_sync(rt: Handle, requests: UnboundedReceiver<MatrixRequest>) {
    let (login_sender, mut login_receiver) = tokio::sync::mpsc::channel(1);
    let identity_reset: IdentityResetSlot = Arc::new(Mutex::new(None));
    // Set once the SDK finishes each session's post-login e2ee setup.
    let (e2ee_ready_sender, e2ee_ready) = watch::channel(false);
    // Counts the UIs that have attached to this process, see `MatrixRequest::AttachUi`.
    let (ui_generation_sender, mut ui_generation) = watch::channel(0_u64);
    let (session_sender, session_receiver) = watch::channel(SessionState::Restoring);
    let executor = notifications::spawn_executor(session_receiver);
    let (background_sync_sender, mut background_sync_requests) = tokio::sync::mpsc::unbounded_channel::<BackgroundSyncRequest>();
    let push_requests = push::spawn_pusher_manager(session_sender.subscribe(), background_sync_sender);

    // Spawn the async worker task that handles matrix requests.
    // We must do this now such that the matrix worker task can listen for incoming login requests
    // from the UI, and forward them to this task (via the login_sender --> login_receiver).
    let mut matrix_worker_task_handle = rt.spawn(matrix_worker_task(requests, login_sender, ui_generation_sender, executor.clone(), identity_reset.clone(), e2ee_ready, session_sender.subscribe(), push_requests));

    let most_recent_user_id = persistence::most_recent_user_id().await;
    log!("Most recent user ID: {most_recent_user_id:?}");
    // The OS can add its own arguments when it launches Robrix (e.g., for a notification), which just fail this parse.
    // The links that it opens in Robrix are arguments too, which `deep_links` handles.
    let app_urls = crate::deep_links::get_app_urls();
    let cli_parse_result = Cli::try_parse_from(std::env::args().filter(|arg| !app_urls.is_url_to_open(arg)));
    let cli_has_valid_username_password = cli_parse_result.as_ref()
        .is_ok_and(|cli| !cli.user_id.is_empty() && !cli.password.is_empty());
    log!("CLI parsing succeeded? {}. CLI has valid UN+PW? {}",
        cli_parse_result.as_ref().is_ok(),
        cli_has_valid_username_password,
    );
    let wait_for_login = !cli_has_valid_username_password && (
        most_recent_user_id.is_none()
            || std::env::args().any(|arg| arg == "--login-screen" || arg == "--force-login")
    );
    log!("Waiting for login? {}", wait_for_login);

    // A login failure for the login screen, which we show once a UI is attached,
    // since this process may have started without one.
    let mut login_failure: Option<String> = None;
    let new_login_opt = if !wait_for_login {
        let specified_username = cli_parse_result.as_ref().ok().and_then(|cli|
            username_to_full_user_id(
                &cli.user_id,
                cli.homeserver.as_deref(),
            )
        );
        log!("Trying to restore session for user: {:?}",
            specified_username.as_ref().or(most_recent_user_id.as_ref())
        );
        match persistence::restore_session(specified_username).await {
            Ok(session) => Some(session),
            Err(e) => {
                let status_err = "Could not restore previous user session.\n\nPlease login again.";
                log!("{status_err} Error: {e:?}");

                if let Ok(cli) = &cli_parse_result {
                    log!("Attempting auto-login from CLI arguments as user '{}'...", cli.user_id);
                    Cx::post_action(LoginAction::CliAutoLogin {
                        user_id: cli.user_id.clone(),
                        homeserver: cli.homeserver.clone(),
                    });
                    match login(cli, LoginRequest::LoginByCli).await {
                        Ok(new_login) => Some(new_login),
                        Err(e) => {
                            error!("CLI-based login failed: {e:?}");
                            let error_message = stringify_login_error(&e);
                            login_failure = Some(format!("Could not login with CLI-provided arguments.\n\nPlease login manually.\n\n{error_message}"));
                            enqueue_rooms_list_update(RoomsListUpdate::Status { status: format!("Login failed: {error_message}") });
                            None
                        }
                    }
                } else {
                    login_failure = Some(status_err.to_string());
                    None
                }
            }
        }
    } else {
        None
    };
    let cli: Cli = cli_parse_result.unwrap_or(Cli::default());
    // `initial_client_opt` holds the client obtained from the session restore or CLI auto-login.
    // On subsequent iterations of the login loop (after a post-auth setup failure), it is `None`,
    // which causes the loop to wait for the user to submit a new manual login request.
    let mut initial_client_opt = new_login_opt;
    // The account whose session ended without a logout, e.g., because its token expired.
    let mut expired_user_id: Option<OwnedUserId> = None;
    // How the last session ended, if a logout or an expired token ended it.
    let mut session_end: Option<SessionEnd> = None;
    // We clean up orphaned db dirs once per process, before the login screen builds any new client.
    let mut cleanup_orphan_db_dirs = Some(persistence::cleanup_orphan_db_dirs());

    'login_loop: loop {
        let (client, _sync_token) = match initial_client_opt.take() {
            Some(login) => login,
            None => {
                session_sender.send_replace(SessionState::SignedOut { ended: session_end });
                // The login screen needs a UI, which a process the OS started for a notification won't have yet.
                let has_ui_attached = ui_generation.wait_for(|generation| *generation > 0).await.is_ok();
                if !has_ui_attached {
                    error!("BUG: the matrix worker task ended before any UI attached.");
                    return;
                }
                if let Some(cleanup) = cleanup_orphan_db_dirs.take() {
                    cleanup.await;
                }
                // Each UI's login screen starts out knowing nothing, so it gets the failure
                // and finds out how the default homeserver logs in.
                let login_failure = login_failure.take();
                let prepare_login_screen = || {
                    Cx::post_action(LoginAction::LoginRequired);
                    if let Some(failure) = &login_failure {
                        Cx::post_action(LoginAction::LoginFailure(failure.clone()));
                    }
                    rt.spawn(discover_login_methods(String::new()));
                };
                prepare_login_screen();
                loop {
                    log!("Waiting for login request...");
                    let login_request = tokio::select! {
                        login_request = login_receiver.recv() => login_request,
                        Ok(()) = ui_generation.changed() => {
                            prepare_login_screen();
                            continue;
                        }
                    };
                    match login_request {
                        Some(login_request) => {
                            match login(&cli, login_request).await {
                                Ok((client, sync_token)) => break (client, sync_token),
                                Err(e) => {
                                    error!("Login failed: {e:?}");
                                    let error_message = stringify_login_error(&e);
                                    enqueue_rooms_list_update(RoomsListUpdate::Status { status: format!("Login failed: {error_message}") });
                                    Cx::post_action(LoginAction::LoginFailure(error_message));
                                }
                            }
                        },
                        None => {
                            error!("BUG: login_receiver hung up unexpectedly");
                            let err = String::from("Please restart Robrix.\n\nUnable to listen for login requests.");
                            Cx::post_action(LoginAction::LoginFailure(err.clone()));
                            enqueue_rooms_list_update(RoomsListUpdate::Status {
                                status: err,
                            });
                            return;
                        }
                    }
                }
            }
        };

        // The login screen is done, so we no longer need its prebuilt client.
        PREBUILT_LOGIN_CLIENT.lock().await.take();

        let logged_in_user_id: OwnedUserId = client.user_id()
            .expect("BUG: Client::user_id() returned None after successful login!")
            .to_owned();
        // Logging in as a different account than the expired one starts fresh, as if we had logged out.
        let is_account_switch = expired_user_id.take().is_some_and(|expired| expired != logged_in_user_id);
        if is_account_switch {
            log!("Logged in as a different account; clearing the previous account's state.");
            Cx::post_action(MainDesktopUiAction::CloseAllTabs { on_close_all: Arc::new(Notify::new()) });
            Cx::post_action(NavigationBarAction::CloseSettings);
            if let Err(e) = clear_app_state(&LogoutConfig::default()).await {
                error!("Failed to clear the previous account's state: {e}");
            }
        }
        let status = format!("Logged in as {}.\n → Loading rooms...", logged_in_user_id);
        enqueue_rooms_list_update(RoomsListUpdate::Status { status });

        // Store this active client in our global Client state so that other tasks can access it.
        if let Some(_existing) = CLIENT.lock().unwrap().replace(client.clone()) {
            error!("BUG: unexpectedly replaced an existing client when initializing the matrix client.");
        }

        // Event caches written by builds from before the thread fixes hold stale thread data,
        // so we clear them once, before any room uses them.
        let event_cache_cleared_file = persistence::persistent_state_dir(&logged_in_user_id).join("event_cache_cleared_for_thread_fixes");
        if !tokio::fs::try_exists(&event_cache_cleared_file).await.unwrap_or(false)
            && let Some(event_cache) = client.event_cache()
        {
            match event_cache.clear_all_rooms().await {
                Ok(()) => if let Err(e) = tokio::fs::write(&event_cache_cleared_file, []).await {
                    warning!("Failed to remember that the event cache was cleared: {e}");
                },
                Err(e) => error!("Failed to clear the event cache: {e}"),
            }
        }

        // An earlier run that crashed mid-write can leave temp files in this account's state dir.
        persistence::remove_leftover_temp_files(&persistence::persistent_state_dir(&logged_in_user_id)).await;

        // Cleared before this session's tasks start, since any of them can set it.
        TOKEN_EXPIRED.store(false, Ordering::Release);
        e2ee_ready_sender.send_replace(false);
        // Why the homeserver rejected this session's token, if it does.
        let (expiry_message_sender, mut expiry_message) = oneshot::channel();
        // Track all async tasks so we can nicely clean them up with abort+await.
        // Generally anything that holds a reference to `Client` should be here.
        let mut session_task_handles: Vec<JoinHandle<()>> = vec![
            // Listen for session changes, e.g., when the access token becomes invalid.
            handle_session_changes(&client, expiry_message_sender),
            // Subscribe before enabling the send queue so we get ALL the updates possible,
            // especially for pending messages that were not yet sent.
            handle_send_queue_subscriber(client.clone(), executor.clone()),
            handle_key_backup_subscriber(client.clone()),
            rt.spawn(replace_old_device_name(client.clone())),
            // The SDK lets only one caller wait on its e2ee setup, so we tell everyone else when it's done.
            rt.spawn({
                let (client, e2ee_ready_sender) = (client.clone(), e2ee_ready_sender.clone());
                async move {
                    client.encryption().wait_for_e2ee_initialization_tasks().await;
                    e2ee_ready_sender.send_replace(true);
                }
            }),
        ];
        client.send_queue().enable_upload_progress(true);
        client.send_queue().set_enabled(true).await;
        session_sender.send_replace(SessionState::Ready(client.clone()));
        let _ = executor.send(ExecutorRequest::Replay { completion: None });

        // The session's UI phase: the first UI to attach sets up sync and notifications,
        // and each UI after it gets its own `UiTasks` on the same client and sync service.
        // A push that comes before any UI sets up sync and notifications without one, which the first UI takes over.
        let mut ui_generation_started = 0;
        let mut sync_service: Option<Arc<SyncService>> = None;
        let mut notifications_sender: Option<NotificationsRequestSender> = None;
        let mut ui_tasks = UiTasks::default();
        let mut has_sync_service_failed = false;
        // Whether this session's verification and membership handlers are set up, which happens once.
        let mut has_session_handlers = false;
        // The tasks that keep a sync without a UI going, until a UI's own `UiTasks` replace them.
        let mut headless_task_handles: Vec<JoinHandle<()>> = Vec::new();
        // The rooms of the events that pushes were about, which a sync without a UI subscribes to.
        let mut push_room_ids: Vec<OwnedRoomId> = Vec::new();

        // Now, this task becomes an infinite loop that starts the UI phase whenever a UI attaches,
        // and monitors the state of the core matrix-related background tasks.
        #[allow(clippy::never_loop)] // unsure if needed, just following tokio's examples.
        loop {
            let latest_ui_generation = *ui_generation.borrow_and_update();
            if latest_ui_generation != ui_generation_started {
                // A session that already ended gets no UI phase, so it never posts a LoginSuccess.
                // A logout can still fail until its point of no return, so until then the session goes on.
                if TOKEN_EXPIRED.load(Ordering::Acquire) || (is_logout_in_progress() && is_logout_past_point_of_no_return()) { break }
                ui_generation_started = latest_ui_generation;
                if let Some(sync_service) = &sync_service
                    && let Some(notifications_sender) = &notifications_sender
                {
                    log!("A new UI attached; restarting the tasks that keep it up to date.");
                    // The UI's own tasks replace those of a sync that ran for pushes, and its rooms list subscribes to every room.
                    abort_and_await_handles(&mut headless_task_handles).await;
                    push_room_ids.clear();
                    if let Some(cleanup) = cleanup_orphan_db_dirs.take() {
                        cleanup.await;
                    }
                    ui_tasks.abort_and_await().await;
                    Cx::post_action(LoginAction::LoginSuccess);
                    notifications_sender.notify_ui_attached();
                    let app_state_load = handle_load_app_state(logged_in_user_id.clone(), notifications_sender.clone());
                    ui_tasks = UiTasks::spawn(&client, sync_service, &e2ee_ready_sender, &executor, app_state_load);
                } else {
                    if let Some(cleanup) = cleanup_orphan_db_dirs.take() {
                        cleanup.await;
                    }
                    if !has_session_handlers {
                        has_session_handlers = true;
                        add_session_handlers(&client, &mut session_task_handles).await;
                    }

                    Cx::post_action(LoginAction::Status {
                        title: "Connecting".into(),
                        status: "Setting up sync service...".into(),
                    });
                    let new_sync_service = match build_sync_service(&client).await {
                        Ok(ss) => ss,
                        Err(e) => {
                            error!("Failed to create SyncService: {e:?}");
                            let err_msg = if is_invalid_token_error(&e) {
                                INVALID_TOKEN_TEXT.to_string()
                            } else {
                                String::from("Please restart Robrix.\n\nFailed to set up syncing with your homeserver.")
                            };
                            login_failure = Some(err_msg.clone());
                            enqueue_popup_notification(err_msg.clone(), PopupKind::Error, None);
                            enqueue_rooms_list_update(RoomsListUpdate::Status { status: err_msg });
                            has_sync_service_failed = true;
                            break;
                        }
                    };

                    // Signal login success now that SyncService::build() has already succeeded,
                    // which is the only step that can fail with an invalid/expired token.
                    // Doing this before sync_service.start() lets the UI transition to the home screen
                    // without waiting for the sync loop to begin.
                    Cx::post_action(LoginAction::LoginSuccess);

                    // The notifications task must be ready before the first sync, so it sees every message in it.
                    let NotificationsTask { join_handle, requests } = notifications::spawn_notifications_task(
                        &client,
                        new_sync_service.room_list_service(),
                        &executor,
                        is_account_switch,
                    ).await;
                    session_task_handles.push(join_handle);
                    // Attempt to load the previously-saved app state.
                    // One-shot, drops on its own; not tracked.
                    let app_state_load = handle_load_app_state(logged_in_user_id.clone(), requests.clone());
                    // These subscribe to the sync service's states before it starts, so they see all of them.
                    ui_tasks = UiTasks::spawn(&client, &new_sync_service, &e2ee_ready_sender, &executor, app_state_load);

                    if let Some(_existing) = SYNC_SERVICE.lock().unwrap().replace(new_sync_service.clone()) {
                        error!("BUG: unexpectedly replaced an existing sync service when initializing the matrix client.");
                    }
                    apply_sync_service_desired_state("initial Matrix sync startup").await;
                    sync_service = Some(new_sync_service);
                    notifications_sender = Some(requests);
                }
                // A UI coming up is a good time to retry any notification actions that haven't finished yet.
                let _ = executor.send(ExecutorRequest::Replay { completion: None });
            }

            tokio::select! {
                // If we were notified but it got cancelled, check the TOKEN_EXPIRED bool.
                _ = TOKEN_EXPIRED_NOTIFY.notified() => {
                    if !TOKEN_EXPIRED.load(Ordering::Acquire) {
                        continue;
                    }
                    break;
                }
                _ = LOGOUT_NOTIFY.notified() => {
                    if !is_logout_in_progress() {
                        continue;
                    }
                    log!("Login loop received logout signal");
                    break;
                }
                // The next iteration starts the UI phase for the UI that just attached.
                Ok(()) = ui_generation.changed() => continue,
                Some(BackgroundSyncRequest { user_id, room_id, reply }) = background_sync_requests.recv() => {
                    // A push for another account or one that already gave up gets nothing, and so does a session that's ending.
                    if user_id != logged_in_user_id
                        || reply.is_closed()
                        || is_logout_in_progress()
                        || TOKEN_EXPIRED.load(Ordering::Acquire)
                    {
                        let _ = reply.send(None);
                        continue;
                    }
                    if sync_service.is_none() {
                        log!("A push came before any UI attached; starting sync and notifications without one.");
                        if !has_session_handlers {
                            has_session_handlers = true;
                            add_session_handlers(&client, &mut session_task_handles).await;
                        }
                        let new_sync_service = match build_sync_service(&client).await {
                            Ok(ss) => ss,
                            Err(e) => {
                                error!("Failed to create SyncService for a push: {e:?}");
                                let _ = reply.send(None);
                                // A UI would end the session for this too, and its login screen says why.
                                if is_invalid_token_error(&e) {
                                    login_failure = Some(INVALID_TOKEN_TEXT.to_string());
                                    has_sync_service_failed = true;
                                    break;
                                }
                                continue;
                            }
                        };
                        // The notifications task must be ready before the first sync, so it sees every message in it.
                        let NotificationsTask { join_handle, requests } = notifications::spawn_notifications_task(
                            &client,
                            new_sync_service.room_list_service(),
                            &executor,
                            is_account_switch,
                        ).await;
                        session_task_handles.push(join_handle);
                        // Without a UI, the saved app state has the user's prefs.
                        requests.set_prefs(persistence::load_saved_notification_prefs(&logged_in_user_id).await);
                        headless_task_handles.push(handle_sync_service_state_subscriber(new_sync_service.state(), executor.clone()));
                        if let Some(_existing) = SYNC_SERVICE.lock().unwrap().replace(new_sync_service.clone()) {
                            error!("BUG: unexpectedly replaced an existing sync service when syncing for a push.");
                        }
                        sync_service = Some(new_sync_service);
                        notifications_sender = Some(requests);
                    }
                    // Without a UI, nothing else subscribes to rooms, so the push's room gets a subscription that brings its event in.
                    if ui_generation_started == 0
                        && let Some(room_id) = room_id
                        && !push_room_ids.contains(&room_id)
                        && let Some(sync_service) = &sync_service
                    {
                        push_room_ids.push(room_id);
                        let room_ids: Vec<&RoomId> = push_room_ids.iter().map(|room_id| room_id.as_ref()).collect();
                        sync_service.room_list_service().set_room_subscriptions(&room_ids).await;
                    }
                    apply_sync_service_desired_state("push received").await;
                    let _ = reply.send(notifications_sender.clone());
                }
                result = &mut matrix_worker_task_handle => {
                    match result {
                        Ok(Ok(())) => {
                            // Check if this is due to logout
                            if is_logout_in_progress() {
                                log!("matrix worker task ended due to logout");
                            } else {
                                error!("BUG: matrix worker task ended unexpectedly!");
                            }
                        }
                        Ok(Err(e)) => {
                            // Check if this is due to logout
                            if is_logout_in_progress() {
                                log!("matrix worker task ended with error due to logout: {e:?}");
                            } else {
                                error!("Error: matrix worker task ended:\n\t{e:?}");
                            }
                        },
                        Err(e) => {
                            error!("BUG: failed to join matrix worker task: {e:?}");
                        }
                    }
                    break;
                }
                Some(result) = OptionFuture::from(ui_tasks.room_list_service_task.as_mut()) => {
                    ui_tasks.room_list_service_task = None;
                    match result {
                        Ok(Ok(())) => {
                            error!("BUG: room list service loop task ended unexpectedly!");
                        }
                        Ok(Err(e)) => {
                            error!("Error: room list service loop task ended:\n\t{e:?}");
                            const ROOM_LIST_FAILED_TEXT: &str = "Please restart Robrix.\n\nThe service that loads your rooms has failed.";
                            rooms_list::enqueue_rooms_list_update(RoomsListUpdate::Status {
                                status: ROOM_LIST_FAILED_TEXT.to_owned(),
                            });
                            enqueue_popup_notification(ROOM_LIST_FAILED_TEXT, PopupKind::Error, None);
                        },
                        Err(e) => {
                            error!("BUG: failed to join room list service loop task: {e:?}");
                        }
                    }
                    break;
                }
                // If the space service fails, we shouldn't kill everything, room sync can still happen.
                Some(result) = OptionFuture::from(ui_tasks.space_service_task.as_mut()) => {
                    ui_tasks.space_service_task = None;
                    match result {
                        Ok(Ok(())) => {
                            error!("BUG: space service loop task ended unexpectedly!");
                        }
                        Ok(Err(e)) => {
                            error!("Error: space service loop task ended:\n\t{e:?}");
                            enqueue_popup_notification(
                                "Spaces sync service has died. Rooms will still be synced, but spaces won't until you restart Robrix.",
                                PopupKind::Error,
                                None,
                            );
                        },
                        Err(e) => {
                            error!("BUG: failed to join space service loop task: {e:?}");
                        }
                    }
                    continue;
                }
            }
        }

        let was_token_expired = TOKEN_EXPIRED.load(Ordering::Acquire);
        let was_logout = is_logout_in_progress();
        if was_token_expired || was_logout || has_sync_service_failed {
            if was_token_expired {
                log!("Token expired; cleaning up session state and waiting for re-login.");
                expired_user_id = Some(logged_in_user_id.clone());
                login_failure = Some(expiry_message.try_recv().unwrap_or(INVALID_TOKEN_TEXT).to_owned());
            } else if was_logout {
                log!("Logout in progress; cleaning up session state and waiting for re-login.");
            }
            session_end = if was_logout {
                Some(SessionEnd::Logout)
            } else {
                was_token_expired.then_some(SessionEnd::TokenExpired)
            };
            // This waits until the notifications task has cancelled the session's notifications.
            if let Some(notifications_sender) = &notifications_sender
                && let Some(end) = session_end
            {
                notifications_sender.end_session(end).await;
            }
            ui_tasks.abort_and_await().await;
            abort_and_await_handles(&mut headless_task_handles).await;
            abort_and_await_handles(&mut session_task_handles).await;
            // An identity reset still waiting on approval belongs to the old session.
            if let Some(reset) = identity_reset.lock().unwrap().take() {
                reset.abandon.notify_one();
            }
            // No-ops if `clear_app_state` already cleared these.
            let _ = CLIENT.lock().unwrap().take();
            let _ = SYNC_SERVICE.lock().unwrap().take();
            SYNC_SERVICE_ASSUMED_RUNNING.store(false, Ordering::Release);
            continue 'login_loop;
        }
        // Unexpected break (e.g. matrix_worker_task panicked).
        // This leaves the session's notifications up for the next run, so the task saves its state first.
        if let Some(notifications_sender) = &notifications_sender {
            notifications_sender.notify_ui_detached().await;
        }
        ui_tasks.abort_and_await().await;
        abort_and_await_handles(&mut headless_task_handles).await;
        abort_and_await_handles(&mut session_task_handles).await;
        return;
    }
}

/// Sets up what a session needs once before its first sync, with or without a UI.
async fn add_session_handlers(client: &Client, session_task_handles: &mut Vec<JoinHandle<()>>) {
    // Eagerly fetch the homeserver's supported versions such that it gets cached locally.
    if let Err(e) = client.supported_versions().await {
        warning!("Couldn't cache the homeserver's supported versions: {e:?}");
    }
    session_task_handles.extend([
        // Listen for changes to our verification status and incoming verification requests.
        add_verification_event_handlers_and_sync_client(client.clone()),
        // Listen for changes to our membership in any room, e.g., when we get kicked or banned.
        handle_room_membership_subscriber(client.clone()),
    ]);
    add_room_member_event_handlers(client);
}

async fn build_sync_service(client: &Client) -> Result<Arc<SyncService>, sync_service::Error> {
    SyncService::builder(client.clone())
        .with_offline_mode()
        .build()
        .await
        .map(Arc::new)
}


/// A max limit on concurrent tasks so that we don't tie up all the CPUs
/// (potentially starving the main thread).
static MAX_CONCURRENCY: LazyLock<usize> = LazyLock::new(||
    std::thread::available_parallelism() // SMT/hyperthreads
        .map_or(4, |n| n.get())
        .min(num_cpus::get_physical()) // real CPU count
        .saturating_sub(2) // leave a core or two for the main UI thread, etc
        .clamp(2, 16)
);

/// The main async task that listens for changes to all rooms.
///
/// No rooms are shown until `is_media_preview_config_loaded` is true, since we'd fetch avatars that should be hidden.
async fn room_list_service_loop(
    room_list_service: Arc<RoomListService>,
    mut is_media_preview_config_loaded: watch::Receiver<bool>,
) -> Result<()> {
    let all_rooms_list = room_list_service.all_rooms().await?;
    handle_room_list_service_loading_state(all_rooms_list.loading_state());

    let (room_diff_stream, room_list_dynamic_entries_controller) =
        // TODO: paginate room list to avoid loading all rooms at once
        all_rooms_list.entries_with_dynamic_adapters(usize::MAX);

    // By default, our rooms list should only show rooms that are:
    // 1. not spaces, except invited ones (joined spaces are handled by the SpaceService,
    //    which can only ever see spaces we've already joined),
    // 2. not left (clients don't typically show rooms that the user has already left),
    // 3. not outdated (don't show tombstoned rooms whose successor is already joined).
    room_list_dynamic_entries_controller.set_filter(Box::new(
        filters::new_filter_all(vec![
            Box::new(filters::new_filter_any(vec![
                Box::new(filters::new_filter_not(Box::new(filters::new_filter_space()))),
                Box::new(filters::new_filter_invite()),
            ])),
            Box::new(filters::new_filter_non_left()),
            Box::new(filters::new_filter_deduplicate_versions()),
        ])
    ));

    let mut all_known_rooms: Vector<RoomListServiceRoomInfo> = Vector::new();
    let mut subscribed_rooms: HashSet<OwnedRoomId, ConstHasher> = HashSet::default();
    let current_user_id = current_user_id();
    let mut room_list_service_state = room_list_service.state();

    // The previous session's rooms are still loaded if it ended without a full logout, e.g., an expired token.
    // A new UI needs fresh ones too, since the earlier UI already took their timeline endpoints.
    ALL_JOINED_ROOMS.lock().unwrap().clear();
    enqueue_rooms_list_update(RoomsListUpdate::ClearRooms);
    enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(VecDiff::Clear));

    let _ = is_media_preview_config_loaded.wait_for(|is_loaded| *is_loaded).await;
    pin_mut!(room_diff_stream);
    loop {
        let batch = tokio::select! {
            batch = room_diff_stream.next() => {
                let Some(batch) = batch else { break };
                batch
            }
            Some(state) = room_list_service_state.next() => {
                // The SDK drops our room subscriptions when the homeserver expires the sync session,
                // which it recovers from by setting up again, so then we resubscribe to every room.
                if !matches!(state, room_list_service::State::SettingUp | room_list_service::State::Recovering) {
                    continue;
                }
                subscribed_rooms.clear();
                // No room changes here, just the resubscription below.
                Vec::new()
            }
        };
        let mut peekable_diffs = batch.into_iter().peekable();
        while let Some(diff) = peekable_diffs.next() {
            let is_reset = matches!(diff, VectorDiff::Reset { .. });
            match diff {
                VectorDiff::Append { values: new_rooms }
                | VectorDiff::Reset { values: new_rooms } => {
                    // Append and Reset are identical, except that Reset replaces the list instead of adding to it.
                    let _num_new_rooms = new_rooms.len();
                    let mut old_rooms: HashMap<OwnedRoomId, RoomListServiceRoomInfo, ConstHasher> = HashMap::default();
                    if is_reset {
                        if LOG_ROOM_LIST_DIFFS { log!("room_list: diff Reset, old length {}, new length {}", all_known_rooms.len(), new_rooms.len()); }
                        // The SDK sends the whole list again whenever we fall behind on its updates,
                        // so most of these rooms are ones we already have, and those stay loaded.
                        old_rooms.extend(std::mem::take(&mut all_known_rooms).into_iter().map(|room| (room.room_id.clone(), room)));
                    } else {
                        if LOG_ROOM_LIST_DIFFS { log!("room_list: diff Append, old length {}, adding {} new items", all_known_rooms.len(), _num_new_rooms); }
                    }

                    // Parallelize creating each room's RoomListServiceRoomInfo and adding that new room.
                    // We combine `from_room` and `add_new_room` into a single async task per room.
                    // We limit concurrency to ensure that the CPUs don't get flooded by a huge initial sync.
                    let new_room_infos: Vec<RoomListServiceRoomInfo> = stream::iter(
                        new_rooms.into_iter().map(|room| {
                            let old_room = old_rooms.remove(room.room_id());
                            async {
                                let room_info = RoomListServiceRoomInfo::from_room(room.into_inner(), &current_user_id, old_room.is_some()).await;
                                let result = match old_room {
                                    // We may have missed updates to a room we already have, so we check it for changes.
                                    Some(old_room) => update_room(&old_room, &room_info, &room_list_service).await,
                                    None => add_new_room(&room_info).await,
                                };
                                if let Err(e) = result {
                                    error!("Failed to add new room: {:?} ({}); error: {:?}", room_info.display_name, room_info.room_id, e);
                                }
                                room_info
                            }
                        })
                    ).buffered(*MAX_CONCURRENCY).collect().await;

                    // Send room order update with the new room IDs
                    let room_ids = new_room_infos.iter()
                        .map(|r| r.room_id.clone())
                        .collect::<Vec<_>>();
                    if is_reset {
                        // Any old rooms left over aren't in the new list.
                        for room in old_rooms.values() {
                            remove_room(room);
                        }
                        // Replacing the order in one update means the rooms list never sees an empty one.
                        enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                            VecDiff::Reset { values: room_ids }
                        ));
                    } else if !room_ids.is_empty() {
                        enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                            VecDiff::Append { values: room_ids }
                        ));
                    }
                    all_known_rooms.extend(new_room_infos);
                }
                VectorDiff::Clear => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff Clear"); }
                    all_known_rooms.clear();
                    ALL_JOINED_ROOMS.lock().unwrap().clear();
                    enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(VecDiff::Clear));
                    enqueue_rooms_list_update(RoomsListUpdate::ClearRooms);
                }
                VectorDiff::PushFront { value: new_room } => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff PushFront"); }
                    let new_room = RoomListServiceRoomInfo::from_room(new_room.into_inner(), &current_user_id, true).await;
                    let room_id = new_room.room_id.clone();
                    add_new_room(&new_room).await?;
                    enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                        VecDiff::PushFront { value: room_id }
                    ));
                    all_known_rooms.push_front(new_room);
                }
                VectorDiff::PushBack { value: new_room } => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff PushBack"); }
                    let new_room = RoomListServiceRoomInfo::from_room(new_room.into_inner(), &current_user_id, true).await;
                    let room_id = new_room.room_id.clone();
                    add_new_room(&new_room).await?;
                    enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                        VecDiff::PushBack { value: room_id }
                    ));
                    all_known_rooms.push_back(new_room);
                }
                remove_diff @ VectorDiff::PopFront => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff PopFront"); }
                    if let Some(room) = all_known_rooms.pop_front() {
                        enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(VecDiff::PopFront));
                        optimize_remove_then_add_into_update(
                            remove_diff,
                            &room,
                            &mut peekable_diffs,
                            &mut all_known_rooms,
                            &room_list_service,
                            &current_user_id,
                        ).await?;
                    }
                }
                remove_diff @ VectorDiff::PopBack => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff PopBack"); }
                    if let Some(room) = all_known_rooms.pop_back() {
                        enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(VecDiff::PopBack));
                        optimize_remove_then_add_into_update(
                            remove_diff,
                            &room,
                            &mut peekable_diffs,
                            &mut all_known_rooms,
                            &room_list_service,
                            &current_user_id,
                        ).await?;
                    }
                }
                VectorDiff::Insert { index, value: new_room } => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff Insert at {index}"); }
                    let new_room = RoomListServiceRoomInfo::from_room(new_room.into_inner(), &current_user_id, true).await;
                    let room_id = new_room.room_id.clone();
                    add_new_room(&new_room).await?;
                    enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                        VecDiff::Insert { index, value: room_id }
                    ));
                    all_known_rooms.insert(index, new_room);
                }
                VectorDiff::Set { index, value: changed_room } => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff Set at {index}"); }
                    let changed_room = RoomListServiceRoomInfo::from_room(changed_room.into_inner(), &current_user_id, true).await;
                    if let Some(old_room) = all_known_rooms.get(index) {
                        update_room(old_room, &changed_room, &room_list_service).await?;
                    } else {
                        error!("BUG: room list diff: Set index {index} was out of bounds.");
                    }
                    // Send order update (room ID at this index may have changed)
                    enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                        VecDiff::Set { index, value: changed_room.room_id.clone() }
                    ));
                    all_known_rooms.set(index, changed_room);
                }
                remove_diff @ VectorDiff::Remove { index } => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff Remove at {index}"); }
                    if index < all_known_rooms.len() {
                        let room = all_known_rooms.remove(index);
                        enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(VecDiff::Remove { index }));
                        optimize_remove_then_add_into_update(
                            remove_diff,
                            &room,
                            &mut peekable_diffs,
                            &mut all_known_rooms,
                            &room_list_service,
                            &current_user_id,
                        ).await?;
                    } else {
                        error!("BUG: room_list: diff Remove index {index} out of bounds, len {}", all_known_rooms.len());
                    }
                }
                VectorDiff::Truncate { length } => {
                    if LOG_ROOM_LIST_DIFFS { log!("room_list: diff Truncate to {length}"); }
                    // Iterate manually so we can know which rooms are being removed.
                    while all_known_rooms.len() > length {
                        if let Some(room) = all_known_rooms.pop_back() {
                            remove_room(&room);
                        }
                    }
                    all_known_rooms.truncate(length); // sanity check
                    enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                        VecDiff::Truncate { length }
                    ));
                }
            }
        }

        // `set_room_subscriptions()` replaces the whole subscription set rather than adding to it,
        // so hand it every room we still want, but ONLY when that set changes.
        // We use a set type for comparison, not a list, because rooms continuously get reordered.
        let is_wanted = |r: &RoomListServiceRoomInfo| matches!(r.state, RoomState::Invited | RoomState::Joined);
        let mut num_wanted = 0;
        let mut has_new_room = false;
        for room in all_known_rooms.iter().filter(|r| is_wanted(r)) {
            num_wanted += 1;
            has_new_room |= !subscribed_rooms.contains(&room.room_id);
        }
        if has_new_room || num_wanted != subscribed_rooms.len() {
            subscribed_rooms = all_known_rooms.iter()
                .filter(|r| is_wanted(r))
                .map(|r| r.room_id.clone())
                .collect();
            let room_id_refs = subscribed_rooms.iter().map(|r| r.as_ref()).collect::<Vec<_>>();
            room_list_service.set_room_subscriptions(&room_id_refs).await;
        }
    }

    bail!("room list service sync loop ended unexpectedly")
}


/// Attempts to optimize a common RoomListService operation of remove + add.
///
/// If a `Remove` diff (or `PopBack` or `PopFront`) is immediately followed by
/// an `Insert` diff (or `PushFront` or `PushBack`) for the same room,
/// we can treat it as a simple `Set` operation, in which we call `update_room()`.
/// This is much more efficient than removing the room and then adding it back.
///
/// This tends to happen frequently in order to change the room's state
/// or to "sort" the room list by changing its positional order.
async fn optimize_remove_then_add_into_update(
    remove_diff: VectorDiff<RoomListItem>,
    room: &RoomListServiceRoomInfo,
    peekable_diffs: &mut Peekable<impl Iterator<Item = VectorDiff<RoomListItem>>>,
    all_known_rooms: &mut Vector<RoomListServiceRoomInfo>,
    room_list_service: &RoomListService,
    current_user_id: &Option<OwnedUserId>,
) -> Result<()> {
    let next_diff_was_handled: bool;
    match peekable_diffs.peek() {
        Some(VectorDiff::Insert { index: insert_index, value: new_room })
            if room.room_id == new_room.room_id() =>
        {
            if LOG_ROOM_LIST_DIFFS {
                log!("Optimizing {remove_diff:?} + Insert({insert_index}) into Update for room {}", room.room_id);
            }
            let new_room = RoomListServiceRoomInfo::from_room_ref(new_room.deref(), current_user_id, true).await;
            update_room(room, &new_room, room_list_service).await?;
            // Send order update for the insert
            enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                VecDiff::Insert { index: *insert_index, value: new_room.room_id.clone() }
            ));
            all_known_rooms.insert(*insert_index, new_room);
            next_diff_was_handled = true;
        }
        Some(VectorDiff::PushFront { value: new_room })
            if room.room_id == new_room.room_id() =>
        {
            if LOG_ROOM_LIST_DIFFS {
                log!("Optimizing {remove_diff:?} + PushFront into Update for room {}", room.room_id);
            }
            let new_room = RoomListServiceRoomInfo::from_room_ref(new_room.deref(), current_user_id, true).await;
            update_room(room, &new_room, room_list_service).await?;
            // Send order update for the push front
            enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                VecDiff::PushFront { value: new_room.room_id.clone() }
            ));
            all_known_rooms.push_front(new_room);
            next_diff_was_handled = true;
        }
        Some(VectorDiff::PushBack { value: new_room })
            if room.room_id == new_room.room_id() =>
        {
            if LOG_ROOM_LIST_DIFFS {
                log!("Optimizing {remove_diff:?} + PushBack into Update for room {}", room.room_id);
            }
            let new_room = RoomListServiceRoomInfo::from_room_ref(new_room.deref(), current_user_id, true).await;
            update_room(room, &new_room, room_list_service).await?;
            // Send order update for the push back
            enqueue_rooms_list_update(RoomsListUpdate::RoomOrderUpdate(
                VecDiff::PushBack { value: new_room.room_id.clone() }
            ));
            all_known_rooms.push_back(new_room);
            next_diff_was_handled = true;
        }
        _ => next_diff_was_handled = false,
    }
    if next_diff_was_handled {
        peekable_diffs.next(); // consume the next diff
    } else {
        remove_room(room);
    }
    Ok(())
}


/// Invoked when the room list service has received an update that changes an existing room.
async fn fetch_room_members(
    room: &Room,
    memberships: RoomMemberships,
    local_only: bool,
    // Takes the members, and whether none are missing.
    send: impl Fn(Result<(Vec<matrix_sdk::room::RoomMember>, bool), String>),
) {
    let describe_error = |e: Error| {
        error!("Failed to get the members of room {}: {e:?}", room.room_id());
        explain_matrix_error(&e).into_owned()
    };
    let get_local_members = async || {
        // Check this first, as the missing members might arrive while we're getting the others.
        let were_synced = room.are_members_synced();
        let members = room.members_no_sync(memberships).await.map_err(describe_error)?;
        // After a gap in the sync, the SDK assumes that some are missing even if we've just fetched all of them.
        let num_joined = members.iter().filter(|member| *member.membership() == MembershipState::Join).count() as u64;
        let is_complete = were_synced || (num_joined > 0 && num_joined == num_joined_members(room));
        Ok((members, is_complete))
    };
    send(get_local_members().await);
    if !local_only && !room.are_members_synced() {
        match room.sync_members().await {
            Ok(()) => send(get_local_members().await),
            Err(e) => send(Err(describe_error(e))),
        }
    }
}

/// Refreshes any shown list of a room's members when one of them or their power level changes,
/// including a list shown without an open timeline for that room.
fn add_room_member_event_handlers(client: &Client) {
    // Only member events in the timeline are changes: lazy-loaded members (e.g., of a message's sender)
    // arrive in the state section, which this handler doesn't see.
    client.add_event_handler(|ev: Raw<AnySyncTimelineEvent>, room: Room| async move {
        if let Ok(Some(event_type)) = ev.get_field::<String>("type")
            && event_type == "m.room.member"
        {
            Cx::post_action(RoomMembersChanged { room_id: room.room_id().to_owned() });
        }
    });
    // Power levels can change in either section, e.g., in the state section after a gap in the sync.
    client.add_event_handler(|_ev: SyncRoomPowerLevelsEvent, room: Room| async move {
        Cx::post_action(RoomMembersChanged { room_id: room.room_id().to_owned() });
    });
}

async fn update_room(
    old_room: &RoomListServiceRoomInfo,
    new_room: &RoomListServiceRoomInfo,
    room_list_service: &RoomListService,
) -> Result<()> {
    let new_room_id = new_room.room_id.clone();
    if old_room.room_id == new_room_id {
        // Handle state transitions for a room.
        if LOG_ROOM_LIST_DIFFS {
            log!("Room {:?} ({new_room_id}) state went from {:?} --> {:?}", new_room.display_name, old_room.state, new_room.state);
        }
        if old_room.state != new_room.state {
            match new_room.state {
                RoomState::Banned => {
                    // TODO: handle rooms that this user has been banned from.
                    log!("Removing Banned room: {:?} ({new_room_id})", new_room.display_name);
                    remove_room(new_room);
                    return Ok(());
                }
                RoomState::Left => {
                    log!("Removing Left room: {:?} ({new_room_id})", new_room.display_name);
                    // TODO: instead of removing this, we could optionally add it to
                    //       a separate list of left rooms, which would be collapsed by default.
                    //       Upon clicking a left room, we could show a splash page
                    //       that prompts the user to rejoin the room or forget it permanently.
                    //       Currently, we just remove it and do not show left rooms at all.
                    remove_room(new_room);
                    return Ok(());
                }
                RoomState::Joined => {
                    log!("update_room(): adding new Joined room: {:?} ({new_room_id})", new_room.display_name);
                    return add_new_room(new_room).await;
                }
                RoomState::Invited => {
                    log!("update_room(): adding new Invited room: {:?} ({new_room_id})", new_room.display_name);
                    // We can get re-invited without ever seeing that we left, so the joined room has to go first.
                    if old_room.state == RoomState::Joined {
                        remove_room(old_room);
                    }
                    return add_new_room(new_room).await;
                }
                RoomState::Knocked => {
                    // TODO: handle Knocked rooms (e.g., can you re-knock? or cancel a prior knock?)
                    //       for now, drop the room instead of leaving it as a stale entry in the rooms list.
                    log!("Removing Knocked room: {:?} ({new_room_id})", new_room.display_name);
                    remove_room(new_room);
                    return Ok(());
                }
            }
        }

        // We haven't added this joined room yet, since we didn't know whether it was a space.
        if new_room.state == RoomState::Joined && !old_room.has_create_event {
            return add_new_room(new_room).await;
        }

        // First, we check for changes to room data that is relevant to any room,
        // including joined, invited, and other rooms.
        // This includes the room name and room avatar.
        if old_room.room_avatar != new_room.room_avatar {
            log!("Updating room avatar for room {}", new_room_id);
            enqueue_rooms_list_update(RoomsListUpdate::UpdateRoomAvatar {
                room_id: new_room_id.clone(),
                room_avatar: new_room.room_avatar.clone(),
            });
        }
        if old_room.display_name != new_room.display_name
            // An unnamed room is named differently once we learn that it's a space.
            || old_room.is_space != new_room.is_space
        {
            log!("Updating room {} name: {:?} --> {:?}", new_room_id, old_room.display_name, new_room.display_name);

            enqueue_rooms_list_update(RoomsListUpdate::UpdateRoomName {
                new_room_name: RoomNameId::new(new_room.display_name.clone(), new_room_id.clone(), new_room.is_space),
            });
        }

        // Refresh any shown list of this room's members, including one without an open timeline,
        // when its counts change, or when a gap in the sync may have left members missing.
        // (A shown list re-syncs them, so this isn't repeated until the next such update.)
        let may_miss_members = !new_room.members_synced && (old_room.members_synced
            || old_room.latest_event_timestamp != new_room.latest_event_timestamp);
        if may_miss_members
            || old_room.num_joined_members != new_room.num_joined_members
            || old_room.num_invited_members != new_room.num_invited_members
        {
            Cx::post_action(RoomMembersChanged { room_id: new_room_id.clone() });
        }

        // An invited room will often arrive before we get its room creation event,
        // so we can't always know whether it's a space up front; we have to check on every update.
        if old_room.is_space != new_room.is_space {
            enqueue_rooms_list_update(RoomsListUpdate::UpdateIsSpace {
                room_id: new_room_id.clone(),
                is_space: new_room.is_space,
            });
        }

        // If we know anything new about the inviter, send it to the rooms list.
        if old_room.inviter_info != new_room.inviter_info
            && let Some(inviter_info) = new_room.inviter_info.clone()
        {
            enqueue_rooms_list_update(RoomsListUpdate::UpdateInviterInfo {
                room_id: new_room_id.clone(),
                inviter_info,
            });
        }

        // An invite's topic and join rule might arrive after the invite itself.
        if old_room.topic != new_room.topic || old_room.join_rule != new_room.join_rule {
            enqueue_rooms_list_update(RoomsListUpdate::UpdateTopicAndJoinRule {
                room_id: new_room_id.clone(),
                topic: new_room.topic.clone(),
                join_rule: new_room.join_rule.clone(),
            });
        }

        if old_room.is_private != new_room.is_private {
            enqueue_rooms_list_update(RoomsListUpdate::UpdateIsPrivate {
                room_id: new_room_id.clone(),
                is_private: new_room.is_private,
            });
        }

        // Check to see if any room aliases have changed.
        if old_room.canonical_alias != new_room.canonical_alias
            || old_room.alt_aliases != new_room.alt_aliases
        {
            log!("Updating room {} aliases: {:?} --> {:?}",
                new_room_id, old_room.canonical_alias, new_room.canonical_alias,
            );
            enqueue_rooms_list_update(RoomsListUpdate::UpdateAliases {
                room_id: new_room_id.clone(),
                canonical_alias: new_room.canonical_alias.clone(),
                alt_aliases: new_room.alt_aliases.clone(),
            });
        }

        // From here on out, we check for changes to room data that is only relevant to joined rooms:
        // including the latest event, tags, unread counts, is_direct, tombstoned state, power levels, etc.
        // Invited or left rooms don't care about these details.
        if matches!(new_room.state, RoomState::Joined) { 
            // This comes before the latest event, which might include images that should be hidden.
            if old_room.media_rules != new_room.media_rules {
                enqueue_rooms_list_update(RoomsListUpdate::UpdateMediaRules {
                    room_id: new_room_id.clone(),
                    media_rules: new_room.media_rules,
                });
            }

            // we can't just assume the latest event timestamp is larger. If a redaction happens,
            // then the latest event timestamp might go backwards, so we just need to test if they're different.
            if old_room.latest_event_timestamp != new_room.room.latest_event_timestamp()
                // A message of ours may keep its timestamp once it's sent, but it only gets its event ID then.
                || old_room.latest_event_is_unsent != new_room.room.latest_event_is_unsent()
            {
                update_latest_event(&new_room.room).await;
            }

            if old_room.tags != new_room.tags {
                log!("Updating room {} tags from {:?} to {:?}", new_room_id, old_room.tags, new_room.tags);
                enqueue_rooms_list_update(RoomsListUpdate::Tags {
                    room_id: new_room_id.clone(),
                    new_tags: new_room.tags.clone().unwrap_or_default(),
                });
            }

            if old_room.is_marked_unread != new_room.is_marked_unread
                || old_room.num_unread_messages != new_room.num_unread_messages
                || old_room.num_unread_mentions != new_room.num_unread_mentions
            {
                log!("Updating room {}, marked unread {} --> {}, unread messages {} --> {}, unread mentions {} --> {}",
                    new_room_id,
                    old_room.is_marked_unread, new_room.is_marked_unread,
                    old_room.num_unread_messages, new_room.num_unread_messages,
                    old_room.num_unread_mentions, new_room.num_unread_mentions,
                );
                enqueue_rooms_list_update(RoomsListUpdate::UpdateNumUnreadMessages {
                    room_id: new_room_id.clone(),
                    is_marked_unread: Some(new_room.is_marked_unread),
                    unread_messages: UnreadMessageCount::Known(new_room.num_unread_messages),
                    unread_mentions: new_room.num_unread_mentions,
                });
            }

            if old_room.is_direct != new_room.is_direct || old_room.dm_user_id != new_room.dm_user_id {
                log!("Updating room {} is_direct from {} to {}",
                    new_room_id,
                    old_room.is_direct,
                    new_room.is_direct,
                );
                enqueue_rooms_list_update(RoomsListUpdate::UpdateIsDirect {
                    room_id: new_room_id.clone(),
                    is_direct: new_room.is_direct,
                    dm_user_id: new_room.dm_user_id.clone(),
                });
            }

            let mut __timeline_update_senders_opt = None;
            let mut get_timeline_update_senders = |room_id: &RoomId| -> Vec<crossbeam_channel::Sender<TimelineUpdate>> {
                __timeline_update_senders_opt.get_or_insert_with(||
                    ALL_JOINED_ROOMS.lock().unwrap().get(room_id)
                        .map(JoinedRoomDetails::all_timeline_update_senders)
                        .unwrap_or_default()
                ).clone()
            };

            if !old_room.is_tombstoned && new_room.is_tombstoned {
                let successor_room = new_room.room.successor_room();
                log!("Updating room {new_room_id} to be tombstoned, {successor_room:?}");
                enqueue_rooms_list_update(RoomsListUpdate::TombstonedRoom { room_id: new_room_id.clone() });
                let timeline_update_senders = get_timeline_update_senders(&new_room_id);
                if !timeline_update_senders.is_empty() {
                    spawn_fetch_successor_room_preview(
                        room_list_service.client().clone(),
                        successor_room,
                        new_room_id.clone(),
                        timeline_update_senders,
                    );
                } else {
                    error!("BUG: could not find JoinedRoomDetails for newly-tombstoned room {new_room_id}");
                }
            }

            if let Some(nupl) = new_room.user_power_levels
                && old_room.user_power_levels.is_none_or(|oupl| oupl != nupl)
            {
                Cx::post_action(UserPowerLevelsUpdated { room_id: new_room_id.clone(), user_power_levels: nupl });
                let timeline_update_senders = get_timeline_update_senders(&new_room_id);
                if !timeline_update_senders.is_empty() {
                    log!("Updating room {new_room_id} user power levels.");
                    for sender in &timeline_update_senders {
                        let _ = sender.send(TimelineUpdate::UserPowerLevels(nupl));
                    }
                    SignalToUI::set_ui_signal();
                    if let Some(pinned) = ALL_JOINED_ROOMS.lock().unwrap().get(&new_room_id)
                        .and_then(|room_info| room_info.pinned_messages_subscriber.as_ref())
                    {
                        pinned.resend_notifier.notify_one();
                    }
                } else {
                    error!("BUG: could not find JoinedRoomDetails for room {new_room_id} where power levels changed.");
                }
            }

            if !old_room.is_encrypted && new_room.is_encrypted {
                let timeline_update_senders = get_timeline_update_senders(&new_room_id);
                if !timeline_update_senders.is_empty() {
                    log!("Room {new_room_id} is now encrypted.");
                    for sender in &timeline_update_senders {
                        let _ = sender.send(TimelineUpdate::RoomEncrypted);
                    }
                    SignalToUI::set_ui_signal();
                } else {
                    error!("BUG: could not find JoinedRoomDetails for room {new_room_id} that became encrypted.");
                }
            }
        }
        Ok(())
    }
    else {
        warning!("UNTESTED SCENARIO: update_room(): removing old room {}, replacing with new room {}",
            old_room.room_id, new_room_id,
        );
        remove_room(old_room);
        add_new_room(new_room).await
    }
}


/// Invoked when the room list service has received an update to remove an existing room.
fn remove_room(room: &RoomListServiceRoomInfo) {
    // The room list service stops giving us a room once we've moved on to the newer room that replaced it,
    // but we're still in that old room, so we keep it loaded and just hide it from the rooms list.
    if is_outdated_room(&room.room) {
        log!("Hiding outdated room {}, which was replaced by a newer room.", room.room_id);
        enqueue_rooms_list_update(RoomsListUpdate::HideRoom { room_id: room.room_id.clone() });
        // We might've only just learned about its tombstone, so the UI doesn't know about that yet.
        if !room.is_tombstoned {
            enqueue_rooms_list_update(RoomsListUpdate::TombstonedRoom { room_id: room.room_id.clone() });
            let timeline_update_senders = ALL_JOINED_ROOMS.lock().unwrap().get(&room.room_id)
                .map(JoinedRoomDetails::all_timeline_update_senders)
                .unwrap_or_default();
            if !timeline_update_senders.is_empty() {
                spawn_fetch_successor_room_preview(
                    room.room.client(),
                    room.room.successor_room(),
                    room.room_id.clone(),
                    timeline_update_senders,
                );
            }
        }
        return;
    }
    ALL_JOINED_ROOMS.lock().unwrap().remove(&room.room_id);
    enqueue_rooms_list_update(
        RoomsListUpdate::RemoveRoom {
            room_id: room.room_id.clone(),
            // Re-obtain the room's state and whether it's a space,
            // since `room` is often our last snapshot from before it changed.
            new_state: room.room.state(),
            is_space: room.room.is_space(),
        }
    );
}


/// Returns the servers that are likely in the given room, from most to least useful.
///
/// These are needed to join a room that our own homeserver isn't in.
fn via_servers<'a>(
    room: &Room,
    known_member: Option<&UserId>,
    aliases: impl Iterator<Item = &'a OwnedRoomAliasId>,
) -> Vec<OwnedServerName> {
    let mut via: Vec<OwnedServerName> = Vec::new();
    let creators = room.creators().unwrap_or_default();
    let candidates = known_member.into_iter().map(|user_id| user_id.server_name())
        .chain(creators.iter().map(|c| c.server_name()))
        .chain(room.room_id().server_name())
        .chain(aliases.map(|a| a.server_name()));
    for server in candidates {
        if !via.iter().any(|v| v == server) {
            via.push(server.to_owned());
        }
    }
    via
}


/// Invoked when the room list service has received an update with a brand new room.
async fn add_new_room(new_room: &RoomListServiceRoomInfo) -> Result<()> {
    match new_room.state {
        RoomState::Knocked => {
            log!("Got new Knocked room: {:?} ({})", new_room.display_name, new_room.room_id);
            // Note: here we could optionally display Knocked rooms as a separate type of room
            //       in the rooms list, but it's not really necessary at this point.
            return Ok(());
        }
        RoomState::Banned => {
            log!("Got new Banned room: {:?} ({})", new_room.display_name, new_room.room_id);
            // Note: here we could optionally display Banned rooms as a separate type of room
            //       in the rooms list, but it's not really necessary at this point.
            return Ok(());
        }
        RoomState::Left => {
            log!("Got new Left room: {:?} ({:?})", new_room.display_name, new_room.room_id);
            // Note: here we could optionally display Left rooms as a separate type of room
            //       in the rooms list, but it's not really necessary at this point.
            return Ok(());
        }
        RoomState::Invited => {
            let room_name_id = RoomNameId::new(new_room.display_name.clone(), new_room.room_id.clone(), new_room.is_space);
            let via = via_servers(
                &new_room.room,
                new_room.inviter_info.as_ref().map(|i| i.user_id.as_ref()),
                new_room.canonical_alias.iter().chain(&new_room.alt_aliases),
            );
            rooms_list::enqueue_rooms_list_update(RoomsListUpdate::AddInvitedRoom(InvitedRoomInfo {
                room_name_id: room_name_id.clone(),
                inviter_info: new_room.inviter_info.clone(),
                via,
                room_avatar: new_room.room_avatar.clone(),
                canonical_alias: new_room.canonical_alias.clone(),
                alt_aliases: new_room.alt_aliases.clone(),
                topic: new_room.topic.clone(),
                join_rule: new_room.join_rule.clone(),
                is_private: new_room.is_private,
                invite_state: Default::default(),
                is_selected: false,
                is_direct: new_room.is_direct,
                is_space: new_room.is_space,
            }));
            Cx::post_action(AppStateAction::RoomLoadedSuccessfully {
                room_name_id,
                is_invite: true,
            });
            return Ok(());
        }
        // Joined spaces are handled by the SpaceService, so don't handle them here.
        RoomState::Joined if new_room.is_space => return Ok(()),
        // Right after we join a room, we can't tell if it's a space until its state arrives,
        // so we wait to add it until then (in `update_room()`).
        RoomState::Joined if !new_room.has_create_event => return Ok(()),
        RoomState::Joined => { } // Fall through to adding the joined room below.
    }

    let timeline = Arc::new(
        new_room.room.timeline_builder()
            .with_focus(TimelineFocus::Live {
                // we show threads as separate timelines in their own RoomScreen
                hide_threaded_events: true,
            })
            .track_read_marker_and_receipts(TimelineReadReceiptTracking::AllEvents)
            .build()
            .await
            .map_err(|e| anyhow::anyhow!("BUG: Failed to build timeline for room {}: {e}", new_room.room_id))?,
    );
    let (timeline_update_sender, timeline_update_receiver) = crossbeam_channel::unbounded();

    // The subscriber starts lazily when the room is first opened or pre-paginated.
    // All we do here is set up a channel between the UI and backend, for future use.
    let (request_sender, request_receiver) = watch::channel(TimelineRequest {
        backwards_paginate: Vec::new(),
        is_timeline_open: false,
        pending_pagination: Vec::new(),
    });

    // We need to add the room to the `ALL_JOINED_ROOMS` list before we can send
    // an `AddJoinedRoom` update to the RoomsList widget, because that widget might
    // immediately issue a `MatrixRequest` that relies on that room being in `ALL_JOINED_ROOMS`.
    log!("Adding new joined room {}, name: {:?}", new_room.room_id, new_room.display_name);
    ALL_JOINED_ROOMS.lock().unwrap().insert(
        new_room.room_id.clone(),
        JoinedRoomDetails {
            room_id: new_room.room_id.clone(),
            main_timeline: PerTimelineDetails {
                timeline,
                timeline_singleton_endpoints: Some((timeline_update_receiver, request_sender.clone())),
                timeline_update_sender,
                timeline_request_sender: request_sender.clone(),
                timeline_subscriber: TimelineSubscriber::NotStarted {
                    request_receiver,
                },
            },
            thread_timelines: HashMap::new(),
            pending_thread_timelines: HashSet::new(),
            typing_notice_subscriber: None,
            pinned_messages_subscriber: None,
            threads_list_subscriber: None,
            room_info_subscriber: None,
            identity_resets_subscriber: None,
            latest_event_updater: None,
        },
    );
    // A visible RoomScreen might still have this room's previous channel endpoints,
    // which are now dead, so we inform it that there are new endpoints it needs to take & use.
    Cx::post_action(TimelineEndpointsRecreated { room_id: new_room.room_id.clone() });

    let latest_event = new_room.room.latest_event().await;
    let poll = get_latest_poll(&new_room.room, &latest_event).await;
    let latest = get_latest_event_details(&latest_event, poll.as_ref(), &new_room.room).await;
    let room_name_id = RoomNameId::from((new_room.display_name.clone(), new_room.room_id.clone()));
    rooms_list::enqueue_rooms_list_update(RoomsListUpdate::AddJoinedRoom(JoinedRoomInfo {
        latest,
        tags: new_room.tags.clone().unwrap_or_default(),
        num_unread_messages: new_room.num_unread_messages,
        num_unread_mentions: new_room.num_unread_mentions,
        is_marked_unread: new_room.is_marked_unread,
        room_avatar: new_room.room_avatar.clone(),
        room_name_id: room_name_id.clone(),
        canonical_alias: new_room.canonical_alias.clone(),
        alt_aliases: new_room.alt_aliases.clone(),
        has_been_shown: false,
        is_selected: false,
        is_direct: new_room.is_direct,
        dm_user_id: new_room.dm_user_id.clone(),
        is_tombstoned: new_room.is_tombstoned,
        is_private: new_room.is_private,
        user_power_levels: new_room.user_power_levels,
        media_rules: new_room.media_rules,
    }));
    // Start this after the update above, so the rooms list knows about the room first.
    start_latest_event_updater(&new_room.room, latest_event);

    Cx::post_action(AppStateAction::RoomLoadedSuccessfully {
        room_name_id,
        is_invite: false,
    });
    Ok(())
}

/// Returns whether the user needs an invite to get into the given room or space when they're not in it.
/// A room with no known join rule counts as private, since rooms are invite-only by default.
pub fn is_room_private(room: &Room) -> bool {
    match room.join_rule().map(JoinRuleSummary::from) {
        Some(JoinRuleSummary::Public) => false,
        // Anyone who's in one of the allowed rooms can join without an invite.
        join_rule => is_in_allowed_room(&room.client(), join_rule.as_ref()) != Some(true),
    }
}

/// Returns whether the given join rule lets the user join because they're in one of the rooms that it allows.
///
/// Returns `None` if the join rule doesn't list any such rooms.
/// Older homeservers never list them when they tell us about a room that we're not in.
pub fn is_in_allowed_room(client: &Client, join_rule: Option<&JoinRuleSummary>) -> Option<bool> {
    match join_rule {
        Some(JoinRuleSummary::Restricted(restricted) | JoinRuleSummary::KnockRestricted(restricted))
            if !restricted.allowed_room_ids.is_empty() =>
        {
            Some(restricted.allowed_room_ids.iter()
                .any(|room_id| client.get_room(room_id).is_some_and(|allowed| allowed.state() == RoomState::Joined)))
        }
        _ => None,
    }
}

/// Refreshes whether each room restricted to the given room is private, since the user just joined or left it.
pub fn refresh_rooms_restricted_to(client: &Client, room_id: &RoomId) {
    for room in client.joined_rooms().into_iter().chain(client.invited_rooms()) {
        if let Some(JoinRuleSummary::Restricted(restricted) | JoinRuleSummary::KnockRestricted(restricted)) = room.join_rule().map(JoinRuleSummary::from)
            && restricted.allowed_room_ids.iter().any(|allowed_id| allowed_id == room_id)
        {
            enqueue_rooms_list_update(RoomsListUpdate::UpdateIsPrivate {
                room_id: room.room_id().to_owned(),
                is_private: is_room_private(&room),
            });
        }
    }
}

/// Returns whether the given room is outdated, meaning that we're still in it
/// even though we've joined (or since left) the newer room that replaced it.
///
/// The room list service hides outdated rooms (see `room_list_service_loop()`).
pub(crate) fn is_outdated_room(room: &Room) -> bool {
    room.state() == RoomState::Joined
        && room.successor_room()
            .and_then(|successor| room.client().get_room(&successor.room_id))
            .is_some_and(|successor| matches!(successor.state(), RoomState::Joined | RoomState::Left | RoomState::Banned))
}

/// Returns whether the rooms list shows the given room as a joined room, i.e., not as a space or an outdated room.
pub(crate) fn is_listed_joined_room(room: &Room) -> bool {
    room.state() == RoomState::Joined && !room.is_space() && !is_outdated_room(room)
}

/// Loads the given room if it's an outdated room that isn't loaded yet, since the rooms list never loads those.
///
/// It then shows up like any other joined room, just not in the rooms list. Returns whether it got loaded.
async fn load_outdated_room(room: &Room) -> bool {
    if room.is_space() || !is_outdated_room(room) || get_room_timeline(room.room_id()).is_some() {
        return false;
    }
    if get_sync_service().is_none() { return false }
    log!("Loading outdated room {}, which the rooms list hides.", room.room_id());
    enqueue_rooms_list_update(RoomsListUpdate::HideRoom { room_id: room.room_id().to_owned() });
    let room_info = RoomListServiceRoomInfo::from_room_ref(room, &current_user_id(), true).await;
    add_new_room(&room_info).await
        .inspect_err(|e| error!("Failed to load outdated room {}: {e:?}", room.room_id()))
        .is_ok()
}

/// Reads the account-wide list of blocked users from the account data in the local store.
async fn current_blocked_user_list(client: &Client) -> Option<HashSet<OwnedUserId, ConstHasher>> {
    use matrix_sdk::ruma::events::ignored_user_list::IgnoredUserListEventContent;
    let blocked_users = client.account()
        .account_data::<IgnoredUserListEventContent>()
        .await
        .ok()??
        .deserialize()
        .ok()?
        .ignored_users
        .into_keys()
        .collect();

    Some(blocked_users)
}

/// Replaces the list of blocked users, emitting a [`BlockedUsersUpdated`] action if it changed.
fn set_blocked_users(new_list: HashSet<OwnedUserId, ConstHasher>) {
    let mut blocked_users = BLOCKED_USERS.lock().unwrap();
    if *blocked_users == new_list {
        return;
    }
    *blocked_users = new_list;
    drop(blocked_users);
    Cx::post_action(BlockedUsersUpdated(get_blocked_users()));
}

/// Listens for changes to the list of blocked users.
///
/// This function spawns a task that captures a strong `Client` ref,
/// so the caller should abort+await it upon logout to ensure the Client gets dropped.
fn handle_blocked_user_list_subscriber(client: Client) -> JoinHandle<()> {
    let mut subscriber = client.subscribe_to_ignore_user_list_changes();
    Handle::current().spawn(async move {
        if let Some(initial_list) = current_blocked_user_list(&client).await {
            log!("Initial blocked-user list is: {initial_list:?}");
            set_blocked_users(initial_list);
        }

        while let Some(blocked_list) = subscriber.next().await {
            log!("Received an updated blocked-user list: {blocked_list:?}");
            let blocked_users_new = blocked_list
                .into_iter()
                .collect::<HashSet<_, ConstHasher>>();
            set_blocked_users(blocked_users_new);
        }
    })
}

/// Tells the UI whenever the current user's membership in any room changes,
/// e.g., when we leave a room or someone kicks, bans, or invites us.
///
/// This function spawns a task that captures a strong `Client` ref,
/// so the caller should abort+await it upon logout to ensure the Client gets dropped.
fn handle_room_membership_subscriber(client: Client) -> JoinHandle<()> {
    let mut updates = client.room_info_notable_update_receiver();
    let mut known_states: HashMap<OwnedRoomId, RoomState, ConstHasher> = client.rooms().iter()
        .map(|room| (room.room_id().to_owned(), room.state()))
        .collect();
    Handle::current().spawn(async move {
        loop {
            let rooms = match updates.recv().await {
                Ok(update) => client.get_room(&update.room_id).into_iter().collect(),
                // We missed some updates, so any room could have changed.
                Err(broadcast::error::RecvError::Lagged(_)) => client.rooms(),
                Err(broadcast::error::RecvError::Closed) => break,
            };
            for room in rooms {
                let state = room.state();
                let old_state = known_states.insert(room.room_id().to_owned(), state);
                // The rooms list tells the UI about a new room that we're in or invited to.
                let is_new_in_rooms_list = old_state.is_none() && matches!(state, RoomState::Joined | RoomState::Invited);
                if old_state != Some(state) && !is_new_in_rooms_list {
                    enqueue_room_membership_update(RoomMembershipUpdate {
                        room_id: room.room_id().to_owned(),
                        membership: Some(room_membership(&room).await),
                    });
                }
            }
        }
    })
}

/// Returns the current user's membership in the given room,
/// including who kicked or banned them (if anyone did) and how they could get back in.
async fn room_membership(room: &Room) -> RoomMembership {
    let state = room.state();
    let own_user_id = room.own_user_id();
    let mut removed_by = None;
    let mut reason = None;
    // When we leave a room ourselves, its state changes before our own leave event arrives,
    // so our latest member event may still be an older one that didn't remove us.
    if matches!(state, RoomState::Left | RoomState::Banned)
        && let Ok(Some(own_member)) = room.get_member_no_sync(own_user_id).await
        && let event = own_member.event()
        && matches!(event.membership(), MembershipState::Leave | MembershipState::Ban)
        && event.sender() != own_user_id
    {
        let display_name = match room.get_member_no_sync(event.sender()).await.ok().flatten() {
            Some(sender) => sender.display_name().map(ToOwned::to_owned),
            // We often don't have their member info, e.g., if we were only invited or knocking.
            None => room.client().account().fetch_user_profile_of(event.sender()).await.ok()
                .and_then(|profile| profile.get_static::<DisplayName>().ok().flatten()),
        };
        removed_by = Some(RemovedBy { user_id: event.sender().to_owned(), display_name });
        reason = event.reason().map(str::trim).filter(|r| !r.is_empty()).map(ToOwned::to_owned);
    }
    let join_rule = room.join_rule().map(JoinRuleSummary::from);
    // We know this room's full join rule, so if it doesn't list any allowed rooms, there really are none.
    let is_in_allowed_room = is_in_allowed_room(&room.client(), join_rule.as_ref()).unwrap_or(false);
    let join_method = JoinMethod::new(join_rule.as_ref(), Some(is_in_allowed_room));
    let via = via_servers(
        room,
        removed_by.as_ref().map(|by| by.user_id.as_ref()),
        room.canonical_alias().iter().chain(&room.alt_aliases()),
    );
    RoomMembership { state, is_space: room.is_space(), removed_by, reason, join_method, via }
}

/// Asynchronously loads and restores the app state from persistent storage for the given user.
///
/// When a saved state file is found, this emits a `RestoreAppStateFromPersistentState` action
/// so that the app can restore preferences and the dock layout (on desktop).
/// We emit this action even if the dock state is empty to ensure that prefs always get restored.
///
/// The notifications task gets the saved prefs straight from here, so it never waits on the UI for them.
fn handle_load_app_state(user_id: OwnedUserId, notifications_sender: NotificationsRequestSender) -> JoinHandle<()> {
    Handle::current().spawn(async move {
        match load_app_state(&user_id).await {
            Ok(Some(app_state)) => {
                log!("Loaded app state from persistent storage. Restoring now...");
                notifications_sender.set_prefs(NotificationPrefs {
                    is_auto_show_media_unsaved: app_state.unsaved_media_preview_config.media_previews.is_some(),
                    ..NotificationPrefs::from(&app_state.app_prefs)
                });
                Cx::post_action(AppStateAction::RestoreAppStateFromPersistentState(Box::new(app_state)));
            }
            Ok(None) => {
                // No saved file (fresh install) or file was unreadable; nothing to restore.
                notifications_sender.set_prefs(NotificationPrefs::default());
            }
            Err(_e) => {
                notifications_sender.set_prefs(NotificationPrefs::default());
                log!("Failed to restore app state from persistent storage: {_e}");
                enqueue_popup_notification(
                    "Could not restore the previous session's app state.",
                    PopupKind::Warning,
                    None,
                );
            }
        }
    })
}

/// Shown whenever the homeserver tells us our login token is no good.
const INVALID_TOKEN_TEXT: &str = "Your login token is no longer valid.\n\nPlease log in again.";

/// Returns `true` if the given sync service error is due to an invalid/expired access token.
fn is_invalid_token_error(e: &sync_service::Error) -> bool {
    use matrix_sdk::ruma::api::error::ErrorKind;
    let sdk_error = match e {
        sync_service::Error::RoomList(
            matrix_sdk_ui::room_list_service::Error::SlidingSync(err)
        ) => err,
        sync_service::Error::EncryptionSync(
            encryption_sync_service::Error::SlidingSync(err)
        ) => err,
        _ => return false,
    };
    matches!(
        sdk_error.client_api_error_kind(),
        Some(ErrorKind::UnknownToken { .. } | ErrorKind::MissingToken)
    )
}

/// Logs an error with the user's key backup or encryption identity, and returns a message explaining it to the user.
fn describe_recovery_error(what_failed: &str, error: &RecoveryError) -> String {
    error!("{what_failed}: {error:?}");
    let reason = match error {
        RecoveryError::Sdk(e)
        | RecoveryError::SecretStorage(
            SecretStorageError::Sdk(e) | SecretStorageError::ImportError { error: ImportError::Sdk(e), .. }
        ) => explain_matrix_error(e),
        RecoveryError::SecretStorage(SecretStorageError::Verification(ManualVerifyError::Http(e))) => stringify_http_error(e).into(),
        // Turning off recovery leaves behind an empty event, which fails to parse.
        RecoveryError::SecretStorage(SecretStorageError::MissingKeyInfo { .. } | SecretStorageError::Json(_)) => {
            "your account doesn't have a recovery key.".into()
        }
        // Another client reset the encryption identity without saving the new keys with this recovery key.
        RecoveryError::SecretStorage(SecretStorageError::ImportError { error: ImportError::MismatchedPublicKeys, .. }) => {
            "that recovery key is for an older encryption identity. Verify with another device instead, or reset your encryption identity.".into()
        }
        RecoveryError::SecretStorage(SecretStorageError::ImportError { error: ImportError::Key(_) | ImportError::Json(_), .. }) => {
            "the keys saved with that recovery key are missing or broken. Verify with another device instead, or reset your encryption identity.".into()
        }
        RecoveryError::SecretStorage(SecretStorageError::Storage(_)) => STORAGE_PROBLEM_TEXT.into(),
        _ => UNKNOWN_ERROR_TEXT.into(),
    };
    format!("{what_failed}: {reason}")
}

/// Downloads all backed-up keys whenever this device gets access to an existing key backup.
/// The rooms that the user looks at come first, and then the most recent ones.
///
/// The SDK's own `OneShot` strategy requests the keys of all rooms at once, which is too slow for bigger accounts,
/// and if that fails, encrypted messages stay unreadable without any error.
fn handle_key_backup_subscriber(client: Client) -> JoinHandle<()> {
    use matrix_sdk::{encryption::backups::BackupState, EncryptionState};
    /// How many rooms' keys we download at the same time, at most.
    const MAX_DOWNLOADS: usize = 10;
    /// How often we try to download a room's keys if the connection fails.
    const MAX_ATTEMPTS: usize = 3;

    let mut states = client.encryption().backups().state_stream();
    Handle::current().spawn(async move {
        let mut previous_state = BackupState::Unknown;
        while let Some(state) = states.next().await {
            let Ok(state) = state else { continue };
            // The SDK only does this once it receives the backup's decryption key, not after a restart.
            let has_new_access = previous_state == BackupState::Enabling && state == BackupState::Enabled;
            previous_state = state;
            if !has_new_access { continue }

            log!("Downloading the backed-up keys of all rooms.");
            let backups = &client.encryption().backups();
            let mut started = HashSet::new();
            let mut downloads = FuturesUnordered::new();
            let mut max_downloads = 1;
            let mut shortest_time = Duration::MAX;
            loop {
                // The SDK also downloads the keys of all loaded messages, one by one, and those are more important.
                let max_downloads_now = if backups.is_downloading_missing_room_keys() { 1 } else { max_downloads };
                while downloads.len() < max_downloads_now {
                    let prioritized_rooms = client.encryption().prioritized_rooms();
                    // Right after logging in, more rooms are still coming in, so this looks for the next one each time.
                    let Some(room) = client.joined_rooms().into_iter()
                        .filter(|room| !matches!(room.encryption_state(), EncryptionState::NotEncrypted) && !started.contains(room.room_id()))
                        .max_by_key(|room| {
                            let priority = prioritized_rooms.iter().position(|room_id| room_id == room.room_id());
                            (priority.map(Reverse), room.recency_stamp())
                        })
                    else { break };
                    let room_id = room.room_id().to_owned();
                    started.insert(room_id.clone());
                    downloads.push(async move {
                        let started_at = Instant::now();
                        for _ in 0..MAX_ATTEMPTS {
                            let Err(e) = backups.download_room_keys_for_room(&room_id).await else { break };
                            error!("Failed to download the backed-up keys of {room_id}: {e:?}");
                            if !wait_to_retry_if_offline(&e).await { break }
                        }
                        started_at.elapsed()
                    });
                }
                let Some(time) = downloads.next().await else { break };
                // We only download more of them at the same time as long as that doesn't slow them down.
                shortest_time = min(shortest_time, time);
                max_downloads = if time < shortest_time * 2 {
                    min(max_downloads_now + 1, MAX_DOWNLOADS)
                } else {
                    max(max_downloads_now - 1, 1)
                };
            }
            log!("Finished downloading the backed-up keys of {} rooms.", started.len());
        }
    })
}

/// Subscribes to changes in the device's recovery state, and sends updates to the UI.
fn handle_recovery_state_subscriber(client: Client, mut e2ee_ready: watch::Receiver<bool>) -> JoinHandle<()> {
    use matrix_sdk::ruma::events::secret_storage::default_key::SecretStorageDefaultKeyEventContent;
    Handle::current().spawn(async move {
        let _ = e2ee_ready.wait_for(|is_ready| *is_ready).await;
        // The SDK always returns that it's disabled until we have a real sync update,
        // so we need to ask the homeserver for the real recovery key status.
        let is_recovery_really_unset = client
            .account()
            .fetch_account_data_static::<SecretStorageDefaultKeyEventContent>()
            .await
            .is_ok_and(|event| event.is_none());
        let mut states = client.encryption().recovery().state_stream();
        let mut verification_states = client.encryption().verification_state();
        let mut state = RecoveryState::Unknown;
        let mut should_remind = true;
        loop {
            tokio::select! {
                Some(new_state) = states.next() => {
                    state = new_state;
                    log!("Recovery state: {state:?}");
                    Cx::post_action(RecoveryAction::StateChanged(state));
                }
                // Verification can become known after the initial recovery update.
                Some(_) = verification_states.next(), if should_remind => {}
                else => break,
            }
            let verification_state = verification_states.get();
            let is_confirmed = match verification_state {
                VerificationState::Unknown => false,
                VerificationState::Unverified => true,
                VerificationState::Verified => match state {
                    RecoveryState::Unknown => false,
                    RecoveryState::Disabled => is_recovery_really_unset,
                    RecoveryState::Enabled | RecoveryState::Incomplete => true,
                },
            };
            if should_remind && is_confirmed {
                should_remind = false;
                let reminder = match (verification_state, state) {
                    (VerificationState::Unverified, _) => Some(
                        "This device is not verified, so you won't be able to access encrypted messages. Go to settings to verify it."
                    ),
                    (VerificationState::Verified, RecoveryState::Disabled) => Some(
                        "A recovery key hasn't been set up. Go to Settings to set one up so you can restore your encrypted messages on a new device."
                    ),
                    (VerificationState::Verified, RecoveryState::Incomplete) => Some(
                        "This device can't read your full encrypted history yet. Enter your recovery key in Encryption Settings."
                    ),
                    _ => None,
                };
                if let Some(reminder) = reminder {
                    enqueue_popup_notification(reminder, PopupKind::Warning, Some(15.0));
                }
            }
        }
    })
}

/// Subscribes to session change notifications from the Matrix client.
///
/// When the homeserver rejects the access token with a 401 `M_UNKNOWN_TOKEN` error
/// (e.g., the token was revoked or expired), this sends the login task the message for
/// the [`LoginAction::LoginFailure`] that prompts the user to log in again.
fn handle_session_changes(client: &Client, expiry_message: oneshot::Sender<&'static str>) -> JoinHandle<()> {
    let mut receiver = client.subscribe_to_session_changes();
    Handle::current().spawn(async move {
        loop {
            match receiver.recv().await {
                // Logging out revokes the token too, so any request that's still going then gets rejected.
                // If the logout fails, the next request tells us whether the token is really invalid.
                Ok(SessionChange::UnknownToken(_)) if is_logout_in_progress() => {}
                Ok(SessionChange::UnknownToken(data)) => {
                    let soft_logout = data.soft_logout;
                    let msg = if soft_logout {
                        "Your login session has expired.\n\nPlease log in again."
                    } else {
                        INVALID_TOKEN_TEXT
                    };
                    error!("Session token is no longer valid (soft_logout: {soft_logout}). Prompting re-login.");
                    // Sent first, so the login task has it once it sees the token expired.
                    let _ = expiry_message.send(msg);
                    TOKEN_EXPIRED.store(true, Ordering::Release);
                    TOKEN_EXPIRED_NOTIFY.notify_one();
                    // Only prompt once — the SDK will keep emitting UnknownToken
                    // for every rejected request, but one re-login prompt suffices.
                    break;
                }
                // The client's session callbacks already saved any tokens a refresh rotated.
                Ok(SessionChange::TokensRefreshed) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => {
                    break;
                }
            }
        }
    })
}

pub(crate) const SEND_QUEUE_RETRY_DELAY: Duration = Duration::from_secs(5);

/// Returns how long to wait before retrying a send that failed with the given recoverable error,
/// which is as long as the homeserver asked us to wait if it rate-limited us.
pub(crate) fn get_send_retry_delay(error: &matrix_sdk::Error) -> Duration {
    match error.client_api_error_kind() {
        Some(ErrorKind::LimitExceeded(data)) => match data.retry_after {
            Some(RetryAfter::Delay(delay)) => delay,
            Some(RetryAfter::DateTime(time)) => time.duration_since(SystemTime::now()).unwrap_or(SEND_QUEUE_RETRY_DELAY),
            None => SEND_QUEUE_RETRY_DELAY,
        },
        _ => SEND_QUEUE_RETRY_DELAY,
    }
}

/// What a queued send request was for.
enum LocalSendKind {
    Message,
    ThreadMessage,
    Attachment,
    Edit,
    Reaction { key: String },
    Redaction,
    /// A vote in a poll, which takes back the user's earlier vote if it's for no answers.
    Vote { takes_back: bool },
    PollEnd,
}

impl LocalSendKind {
    /// Returns `None` for a cancelled event, since the send queue doesn't report failures of those.
    fn new(content: LocalEchoContent) -> Option<Self> {
        Some(match content {
            LocalEchoContent::Event { serialized_event, .. } => match serialized_event.deserialize() {
                Ok(content) if is_edit(&content) => Self::Edit,
                Ok(AnyMessageLikeEventContent::RoomMessage(msg)) => match msg.msgtype {
                    _ if matches!(msg.relates_to, Some(Relation::Thread(_))) => Self::ThreadMessage,
                    MessageType::Image(_) | MessageType::Video(_)
                    | MessageType::File(_) | MessageType::Audio(_) => Self::Attachment,
                    _ => Self::Message,
                },
                Ok(AnyMessageLikeEventContent::Reaction(reaction)) => Self::Reaction { key: reaction.relates_to.key },
                Ok(AnyMessageLikeEventContent::UnstablePollResponse(response)) => Self::Vote {
                    takes_back: response.poll_response.answers.is_empty(),
                },
                Ok(AnyMessageLikeEventContent::UnstablePollEnd(_)) => Self::PollEnd,
                _ => Self::Message,
            },
            LocalEchoContent::React { key, .. } => Self::Reaction { key },
            LocalEchoContent::Redaction { .. } => Self::Redaction,
            LocalEchoContent::Cancelled => return None,
        })
    }
}

/// Watches the send queue for any failures and handles them appropriately.
///
/// Recoverable errors will re-enable the send queue after a delay so messages
/// can be auto-retried. Unrecoverable errors show a popup (unless a notification
/// says the same about a message), and the failed request blocks anything queued
/// after it until it's retried or cancelled. The executor takes care of edits
/// and deletions that failed for good, since the user has to hear about those.
fn handle_send_queue_subscriber(client: Client, executor: ExecutorSender) -> JoinHandle<()> {
    let mut updates = client.send_queue().subscribe();
    Handle::current().spawn(async move {
        let mut kinds: HashMap<OwnedTransactionId, LocalSendKind> = HashMap::new();
        // Failed reactions and poll updates from a previous run would block their room's queue.
        match client.send_queue().local_echoes().await {
            Ok(echoes) => for (_, echoes) in echoes {
                kinds.extend(echoes.iter().filter_map(|echo| Some((echo.transaction_id.clone(), LocalSendKind::new(echo.content.clone())?))));
                cancel_hidden_failed_sends(echoes).await
            }
            Err(e) => warning!("Couldn't check for previously failed send requests: {e}"),
        }
        // The time when a room's queue should be woken up after a recoverable failure.
        let mut reenable_at: HashMap<OwnedRoomId, Instant> = HashMap::new();
        // If we missed updates and don't know which rooms they're for, we set this
        // to ensure that all rooms' queues get re-enabled.
        let mut reenable_all_at: Option<Instant> = None;

        loop {
            let next_wakeup = reenable_at.values().copied().min().into_iter().chain(reenable_all_at).min();
            tokio::select! {
                res = updates.recv() => match res {
                    Ok(SendQueueUpdate { room_id, update }) => match update {
                        RoomSendQueueUpdate::NewLocalEvent(echo) => {
                            if let Some(kind) = LocalSendKind::new(echo.content) {
                                kinds.insert(echo.transaction_id, kind);
                            }
                        }
                        RoomSendQueueUpdate::SentEvent { transaction_id, .. }
                        | RoomSendQueueUpdate::CancelledLocalEvent { transaction_id } => {
                            kinds.remove(&transaction_id);
                        }
                        RoomSendQueueUpdate::SendError { transaction_id, error, is_recoverable } => {
                            if is_recoverable {
                                // If we're offline, the sync state subscriber will re-enable the send queue upon reconnect.
                                if !is_offline() && sync_service_desired_running() {
                                    let delay = get_send_retry_delay(&error);
                                    warning!("Recoverable send error in room {room_id}, retrying in {delay:?}: {error}");
                                    reenable_at.insert(room_id, Instant::now() + delay);
                                }
                                continue;
                            }

                            error!("Unrecoverable send error in room {room_id}: {error:?}");
                            let room = client.get_room(&room_id);
                            let mut is_message = false;
                            if let Some(room) = &room {
                                match room.send_queue().subscribe().await {
                                    Ok((echoes, _)) => {
                                        is_message = echoes.iter()
                                            .any(|echo| echo.transaction_id == transaction_id && notifications::is_rejected_message(echo));
                                        cancel_hidden_failed_sends(echoes).await
                                    }
                                    Err(e) => warning!("Couldn't check for failed send requests in room {room_id}: {e}"),
                                }
                            }
                            let room_name = match &room {
                                Some(room) => RoomNameId::from_room(room).await,
                                None => RoomNameId::empty(room_id.clone()),
                            };
                            let desc = stringify_send_error(&error);
                            let msg = match kinds.get(&transaction_id) {
                                Some(LocalSendKind::Message) => format!("Couldn't send a message in {room_name}: {desc}\n\nOpen the message's menu to edit, retry, or cancel it. Future messages won't send until you do."),
                                Some(LocalSendKind::ThreadMessage) => format!("Couldn't send a thread reply in {room_name}: {desc}\n\nOpen that thread to retry or cancel it. Future messages won't send until you do."),
                                Some(LocalSendKind::Attachment) => format!("Couldn't send an attachment in {room_name}: {desc}\n\nOpen the message's menu to retry or cancel it. Future messages won't send until you do."),
                                Some(LocalSendKind::Edit | LocalSendKind::Redaction) => continue,
                                Some(LocalSendKind::Reaction { key }) => format!("Couldn't send your {} reaction in {room_name}: {desc}", get_reaction_name(key)),
                                Some(LocalSendKind::Vote { takes_back }) => format!("Couldn't {} in {room_name}: {desc}", vote_action_text(*takes_back)),
                                Some(LocalSendKind::PollEnd) => format!("Couldn't end the poll in {room_name}: {desc}"),
                                None => format!("Couldn't send to {room_name}: {desc}"),
                            };
                            let popup = PopupItem { message: msg.into(), kind: PopupKind::Error, auto_dismissal_duration: Some(8.0), id: None };
                            if is_message {
                                let _ = executor.send(ExecutorRequest::ShowRejectionPopup { room_id, popup });
                            } else {
                                enqueue_popup_item(popup);
                            }
                        }
                        _ => {}
                    },
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        warning!("Send queue update receiver lagged and we missed {n} messages.");
                        if !is_offline() && sync_service_desired_running() {
                            reenable_all_at = Some(Instant::now() + SEND_QUEUE_RETRY_DELAY);
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                _ = async { tokio::time::sleep_until(next_wakeup.unwrap()).await},
                    if next_wakeup.is_some() =>
                {
                    let now = Instant::now();
                    if reenable_all_at.is_some_and(|at| at <= now) {
                        reenable_all_at = None;
                        reenable_at.clear();
                        client.send_queue().set_enabled(true).await;
                        continue;
                    }
                    let due: Vec<OwnedRoomId> = reenable_at.iter()
                        .filter(|(_, at)| **at <= now)
                        .map(|(room_id, _)| room_id.clone())
                        .collect();
                    for room_id in due {
                        reenable_at.remove(&room_id);
                        if let Some(room) = client.get_room(&room_id) {
                            room.send_queue().set_enabled(true);
                        }
                    }
                }
            }
        }
    })
}

/// Cancels failed requests that user can't retry or cancel (reactions, votes, and poll ends),
/// since you can't see them as timeline events, and they'll block everything queued after it.
///
/// The executor does that for failed edits and deletions, once it has told the user about them.
async fn cancel_hidden_failed_sends(echoes: Vec<LocalEcho>) {
    for echo in echoes {
        let LocalEchoContent::Event { serialized_event, send_handle, send_error: Some(_) } = echo.content else { continue };
        if has_own_timeline_item(&serialized_event) || serialized_event.deserialize().is_ok_and(|content| is_edit(&content)) { continue }
        match send_handle.abort().await {
            Ok(true) => log!("Cancelled failed send request {}, which couldn't be retried.", echo.transaction_id),
            Ok(false) => { }
            Err(e) => error!("Failed to cancel failed send request {}: {e}", echo.transaction_id),
        }
    }
}

/// Returns whether a queued event shows up as its own timeline event, unlike an edit, a reaction, a vote or a poll end.
pub(crate) fn has_own_timeline_item(serialized_event: &SerializableEventContent) -> bool {
    serialized_event.deserialize().map_or(true, |content| is_own_timeline_item(&content))
}

/// Returns whether an event with this content shows up as its own timeline event, see [`has_own_timeline_item()`].
pub(crate) fn is_own_timeline_item(content: &AnyMessageLikeEventContent) -> bool {
    match content {
        AnyMessageLikeEventContent::Reaction(_)
            | AnyMessageLikeEventContent::UnstablePollResponse(_)
            | AnyMessageLikeEventContent::UnstablePollEnd(_) => false,
        content => !is_edit(content),
    }
}

/// Returns whether this is an edit of a message or a poll.
fn is_edit(content: &AnyMessageLikeEventContent) -> bool {
    get_edited_event_id(content).is_some()
}

/// Returns the message or poll that this is an edit of, if it's one.
pub(crate) fn get_edited_event_id(content: &AnyMessageLikeEventContent) -> Option<&EventId> {
    match content {
        AnyMessageLikeEventContent::RoomMessage(msg) => match &msg.relates_to {
            Some(Relation::Replacement(edit)) => Some(&edit.event_id),
            _ => None,
        },
        AnyMessageLikeEventContent::UnstablePollStart(UnstablePollStartEventContent::Replacement(edit)) => Some(&edit.relates_to.event_id),
        _ => None,
    }
}

fn handle_sync_service_state_subscriber(
    mut subscriber: Subscriber<sync_service::State>,
    executor: ExecutorSender,
) -> JoinHandle<()> {
    log!("Initial sync service state is {:?}", subscriber.get());
    Handle::current().spawn(async move {
        while let Some(state) = subscriber.next().await {
            log!("Received a sync service state update: {state:?}");
            match state {
                sync_service::State::Error(e) => {
                    SYNC_SERVICE_ASSUMED_RUNNING.store(false, Ordering::Release);
                    if is_invalid_token_error(&e) {
                        // That's expected during a logout, see `handle_session_changes()`.
                        if is_logout_in_progress() { continue }
                        // The access token is invalid; the login task posts a LoginAction::LoginFailure
                        // once it has torn down this session, so just log here.
                        // Stop the sync service and exit this loop to prevent further
                        // state transitions (e.g., Offline) from triggering misleading
                        // "cannot reach homeserver" notifications.
                        // Setting TOKEN_EXPIRED signals the main monitoring loop to
                        // tear down the current session and wait for re-login.
                        error!("Sync service stopped due to invalid/expired access token: {e}.");
                        TOKEN_EXPIRED.store(true, Ordering::Release);
                        TOKEN_EXPIRED_NOTIFY.notify_one();
                        if let Some(ss) = get_sync_service() {
                            ss.stop().await;
                            SYNC_SERVICE_ASSUMED_RUNNING.store(false, Ordering::Release);
                        }
                        break;
                    } else {
                        if !sync_service_desired_running() {
                            log!("Not restarting sync service after error because lifecycle currently wants it stopped: {e}.");
                            continue;
                        }
                        log!("Restarting sync service due to error: {e}.");
                        if get_sync_service().is_some() {
                            apply_sync_service_desired_state("sync service error restart").await;
                        } else {
                            enqueue_popup_notification(
                                "Unable to restart the Matrix sync service.\n\nPlease quit and restart Robrix.",
                                PopupKind::Error,
                                None,
                            );
                        }
                    }
                }
                _other if TOKEN_EXPIRED.load(Ordering::Acquire) => {
                    log!("Ignoring sync service state update after token expiration.");
                    break;
                }
                other => {
                    IS_OFFLINE.store(matches!(other, sync_service::State::Offline), Ordering::Release);
                    let is_now_running = matches!(other, sync_service::State::Running);
                    Cx::post_action(RoomsListHeaderAction::StateUpdate(other));
                    if is_now_running && let Some(client) = get_client() {
                        client.send_queue().set_enabled(true).await;
                        // Notification actions that failed while we were offline can go out now too.
                        let _ = executor.send(ExecutorRequest::Replay { completion: None });
                    }
                }
            }
        }
    })
}

fn handle_room_list_service_state_subscriber(mut subscriber: Subscriber<room_list_service::State>, executor: ExecutorSender) -> JoinHandle<()> {
    /// How long the room list service can go without a sync response while it's running
    /// before we stop calling it fully synced: 30s for the server to answer an idle long-poll, plus slack for slow networks.
    const STALLED_SYNC_TIMEOUT: Duration = Duration::from_secs(40);

    let state = subscriber.get();
    log!("Initial room list service state is {state:?}");
    Handle::current().spawn(async move {
        let (last_synced_at_sender, last_synced_at_receiver) = watch::channel(None);
        let post_sync_status = |is_fully_synced| {
            Cx::post_action(RoomsListHeaderAction::SetSyncStatus(RoomListSyncStatus {
                is_fully_synced,
                last_sync_time: last_synced_at_receiver.clone(),
            }));
            if is_fully_synced {
                let _ = executor.send(ExecutorRequest::Synced);
            }
        };
        let mut is_fully_synced = matches!(state, room_list_service::State::Running);
        post_sync_status(is_fully_synced);
        loop {
            // We get a state update after every sync response, even if the state didn't change,
            // so going this long without one while running means the sync has stalled.
            let next_state = if !is_fully_synced {
                subscriber.next().await
            } else if let Ok(next_state) = tokio::time::timeout(STALLED_SYNC_TIMEOUT, subscriber.next()).await {
                next_state
            } else {
                log!("The room list service hasn't received a sync response in {STALLED_SYNC_TIMEOUT:?}.");
                is_fully_synced = false;
                post_sync_status(is_fully_synced);
                continue;
            };
            let Some(state) = next_state else { break };
            // Every state update besides these comes right after a sync response.
            if !matches!(state, room_list_service::State::Error { .. } | room_list_service::State::Terminated { .. }) {
                last_synced_at_sender.send_replace(Some(MilliSecondsSinceUnixEpoch::now()));
                record_sync_time();
            }
            let is_now_fully_synced = matches!(state, room_list_service::State::Running);
            if is_now_fully_synced != is_fully_synced {
                is_fully_synced = is_now_fully_synced;
                log!("Received a room list service state update: {state:?}");
                post_sync_status(is_fully_synced);
                // Our own profile is only fetched once, so we fetch it again in case that failed while we weren't synced.
                if is_fully_synced && let Some(user_id) = current_user_id() {
                    submit_async_request(MatrixRequest::GetUserProfile {
                        user_id,
                        room_id: None,
                        local_only: false,
                    });
                }
            }
        }
    })
}

fn handle_room_list_service_loading_state(mut loading_state: Subscriber<RoomListLoadingState>) {
    log!("Initial room list loading state is {:?}", loading_state.get());
    Handle::current().spawn(async move {
        while let Some(state) = loading_state.next().await {
            log!("Received a room list loading state update: {state:?}");
            match state {
                RoomListLoadingState::NotLoaded => {
                    enqueue_rooms_list_update(RoomsListUpdate::NotLoaded);
                }
                RoomListLoadingState::Loaded { maximum_number_of_rooms } => {
                    enqueue_rooms_list_update(RoomsListUpdate::LoadedRooms { max_rooms: maximum_number_of_rooms });
                    // The SDK docs state that we cannot move from the `Loaded` state
                    // back to the `NotLoaded` state, so we can safely exit this task here.
                    return;
                }
            }
        }
    });
}

/// Spawns an async task to fetch the RoomPreview for the given successor room.
///
/// After the fetch completes, this emites a [`RoomPreviewAction`]
/// containing the fetched room preview or an error if it failed.
fn spawn_fetch_successor_room_preview(
    client: Client,
    successor_room: Option<SuccessorRoom>,
    tombstoned_room_id: OwnedRoomId,
    timeline_update_senders: Vec<crossbeam_channel::Sender<TimelineUpdate>>,
) {
    Handle::current().spawn(async move {
        log!("Updating room {tombstoned_room_id} to be tombstoned, {successor_room:?}");
        let srd = if let Some(SuccessorRoom { room_id, reason }) = successor_room {
            // The tombstone's sender created the successor room, so their homeserver is in it.
            let mut via = Vec::new();
            if let Some(room) = client.get_room(&tombstoned_room_id)
                && let Ok(Some(raw_tombstone)) = room.get_state_event_static::<RoomTombstoneEventContent>().await
                && let Ok(tombstone) = raw_tombstone.deserialize()
            {
                via.push(tombstone.sender().server_name().to_owned());
            }
            match fetch_room_preview(
                &client,
                room_id.deref().into(),
                via.clone(),
            ).await {
                Ok(room_preview) => SuccessorRoomDetails::Full { room_preview, reason },
                Err(e) => {
                    log!("Failed to fetch preview of successor room {room_id}, error: {e:?}");
                    SuccessorRoomDetails::Basic {
                        successor_room: SuccessorRoom { room_id, reason },
                        via,
                    }
                }
            }
        } else {
            log!("BUG: room {tombstoned_room_id} was tombstoned but had no successor room!");
            SuccessorRoomDetails::None
        };

        for sender in &timeline_update_senders {
            let _ = sender.send(TimelineUpdate::Tombstoned(srd.clone()));
        }
        SignalToUI::set_ui_signal();
    });
}

/// Fetches the full preview information for the given `room`.
async fn fetch_room_preview(
    client: &Client,
    room: &RoomOrAliasId,
    via: Vec<OwnedServerName>,
) -> Result<FetchedRoomPreview, matrix_sdk::Error> {
    let room_preview = client.get_room_preview(room, via.clone()).await?;
    let alias = <&RoomId>::try_from(room).err().map(ToOwned::to_owned);
    Ok(FetchedRoomPreview::from(client, room_preview, via, alias))
}

/// Waits until we have the creation event of the given joined room, which says whether it's a space.
///
/// We don't have it right after we join a room, only once that room's state arrives.
pub async fn wait_for_create_event(room: &Room) {
    let mut room_info_updates = room.subscribe_info();
    while room.create_content().is_none() && room.state() == RoomState::Joined {
        if room_info_updates.next().await.is_none() { break }
    }
}

/// Returns the event cache of the given room, if the client has an event cache.
pub async fn get_room_event_cache(client: &Client, room_id: &RoomId) -> Option<(RoomEventCache, Arc<EventCacheDropHandles>)> {
    client.event_cache()?.room(room_id).await.ok()
}

/// Returns the number of unread mentions in the given room, including the ones in its threads.
pub(crate) fn get_num_unread_mentions(room: &Room) -> u64 {
    room.num_unread_mentions() + room.num_unread_thread_mentions()
}

/// Returns whether the given room has unread messages that notify the user or mention them, also in its threads.
pub(crate) fn has_unread_notifying_messages(room: &Room) -> bool {
    room.has_unread_notifying_messages() || get_num_unread_mentions(room) > 0
}

/// Returns the event cache of the given thread, if the client has an event cache.
pub async fn get_thread_event_cache(client: &Client, room_id: &RoomId, thread_root_event_id: &EventId) -> Option<(ThreadEventCache, Arc<EventCacheDropHandles>)> {
    client.event_cache()?.thread(room_id, thread_root_event_id).await.ok()
}

/// Waits for the sync to bring in the linked room, which we've joined.
async fn wait_for_joined_room(client: &Client, room_id: &RoomId) -> Result<Room, String> {
    let wait = |seconds| tokio::time::timeout(Duration::from_secs(seconds), client.await_room_remote_echo(room_id));
    if let Ok(room) = wait(2).await {
        return Ok(room);
    }
    enqueue_popup_notification("Robrix will open your link once its room is loaded.", PopupKind::Info, Some(5.0));
    wait(60).await.map_err(|_| String::from("Couldn't open that link: its room is taking too long to load."))
}

/// Resolves a room link to determine whether we should show it as a room, space, or event.
async fn resolve_room_link(
    client: &Client,
    link: &RoomLink,
    known_room_id: Option<OwnedRoomId>,
) -> Result<RoomLinkDestination, String> {
    // Like `RequestConfig::short_retry()`, but this keeps our client's longer timeout.
    let request_config = client.request_config().retry_limit(3);
    let room_id = match (known_room_id, <&RoomId>::try_from(&*link.room_or_alias_id)) {
        (Some(room_id), _) => room_id,
        (None, Ok(room_id)) => room_id.to_owned(),
        (None, Err(alias)) => {
            let request = get_alias::v3::Request::new(alias.to_owned());
            match client.send(request).with_request_config(request_config).await {
                Ok(response) => response.room_id,
                Err(e) => {
                    let e = Error::from(e);
                    return Err(format!(
                        "Couldn't open the link to {alias}: {}",
                        match e.client_api_error_kind() {
                            Some(ErrorKind::NotFound) => "no room or space has that address.",
                            _ => utils::stringify_matrix_error(&e),
                        },
                    ));
                }
            }
        }
    };
    let mut room = match client.get_room(&room_id) {
        Some(room) => room,
        // We might have joined it, but not synced it yet, e.g., right after a login.
        None => {
            let has_joined = client.send(joined_rooms::v3::Request::new())
                .with_request_config(request_config)
                .await
                .is_ok_and(|response| response.joined_rooms.contains(&room_id));
            if !has_joined {
                return Ok(RoomLinkDestination::NotJoined);
            }
            wait_for_joined_room(client, &room_id).await?
        }
    };
    // We can't tell whether a room that we just joined is a space until its state arrives.
    wait_for_create_event(&room).await;
    // Like the rooms list, we skip over old versions of upgraded rooms (unless one is already loaded),
    // and show the newest version instead.
    //
    // A link to a message still shows that message in its own room, though, even if it's an old version.
    const UPGRADED_ROOM_ERROR: &str =
        "Couldn't open that link: it points to an older version of a room that has since been upgraded.";
    let mut upgraded_room_ids = Vec::new();
    while link.event_id.is_none()
        && (!room.is_space() || room.state() == RoomState::Invited)
        && let Some(successor) = room.successor_room()
        && let Some(successor_room) = client.get_room(&successor.room_id)
        && (room.state() != RoomState::Joined
            || matches!(successor_room.state(), RoomState::Joined | RoomState::Left | RoomState::Banned))
        && get_room_timeline(room.room_id()).is_none()
    {
        upgraded_room_ids.push(room.room_id().to_owned());
        if upgraded_room_ids.contains(&successor.room_id) {
            return Err(UPGRADED_ROOM_ERROR.into());
        }
        room = successor_room;
    }
    if !upgraded_room_ids.is_empty() && !matches!(room.state(), RoomState::Joined | RoomState::Invited) {
        return Err(UPGRADED_ROOM_ERROR.into());
    }
    match room.state() {
        RoomState::Invited => Ok(RoomLinkDestination::Invite(RoomNameId::from_room(&room).await)),
        RoomState::Joined if room.is_space() => Ok(RoomLinkDestination::Space(RoomNameId::from_room(&room).await)),
        RoomState::Joined => {
            let room_id = room.room_id().to_owned();
            // The main room timeline doesn't show thread replies, so a reply must be shown in its thread.
            let thread_root_event_id = match &link.event_id {
                Some(event_id) => match room.load_or_fetch_event(event_id, Some(request_config)).await {
                    Ok(event) => extract_thread_root(event.raw()),
                    Err(e) => return Err(format!(
                        "Couldn't open the linked message: {}",
                        match e.client_api_error_kind() {
                            Some(ErrorKind::NotFound | ErrorKind::Forbidden) =>
                                "it may have been deleted, or you may not have permission to view it.",
                            _ => utils::stringify_matrix_error(&e),
                        },
                    )),
                },
                None => None,
            };
            let timeline_kind = match thread_root_event_id {
                Some(thread_root_event_id) => TimelineKind::Thread { room_id, thread_root_event_id },
                None => TimelineKind::MainRoom { room_id },
            };
            Ok(RoomLinkDestination::Timeline { room_name_id: RoomNameId::from_room(&room).await, timeline_kind })
        }
        RoomState::Left | RoomState::Knocked | RoomState::Banned => Ok(RoomLinkDestination::NotJoined),
    }
}

/// Returns the newest event from someone else that the user has seen in the given timeline,
/// if the given event is the timeline's newest item.
///
/// Edits and reactions aren't timeline items, so seeing the newest item means seeing the ones that came after it, too.
/// Otherwise, a mention that was added by such an edit would stay unread.
async fn get_newest_seen_event_id(timeline: &Timeline, timeline_kind: &TimelineKind, seen_event_id: &EventId) -> Option<OwnedEventId> {
    let is_newest_item = timeline.items().await.iter().rev()
        .filter_map(|item| item.as_event())
        .find(|event| event.event_id() == Some(seen_event_id) || (event.event_id().is_some() && !event.content().is_redacted()))
        .is_some_and(|event| event.event_id() == Some(seen_event_id));
    if !is_newest_item { return None }

    let room = timeline.room();
    let Some(thread_root_event_id) = timeline_kind.thread_root_event_id() else {
        return get_newest_events(room).await.into_iter()
            .find_map(|(event_id, root_event_id)| root_event_id.is_none().then_some(event_id));
    };
    let (room_event_cache, _room_drop_handles) = get_room_event_cache(&room.client(), room.room_id()).await?;
    let (thread_event_cache, _thread_drop_handles) = get_thread_event_cache(&room.client(), room.room_id(), thread_root_event_id).await?;
    let (events, _subscriber) = thread_event_cache.subscribe().await.ok()?;
    for event in events.iter().rev() {
        if event.sender().as_deref() != Some(room.own_user_id())
            && get_thread_root_event_id(&room_event_cache, extract_relation(event.raw())).await.is_some()
        {
            return event.event_id().map(ToOwned::to_owned);
        }
    }
    None
}

/// Returns the newest events from other users in the given room, from newest to oldest, up to the newest message
/// in the main timeline.
///
/// Each event comes with the root of the thread it's in, or `None` if it's in the main timeline.
async fn get_newest_events(room: &Room) -> Vec<(OwnedEventId, Option<OwnedEventId>)> {
    let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), room.room_id()).await else { return Vec::new() };
    let own_user_id = room.own_user_id();
    let mut events = Vec::new();
    let _ = event_cache.rfind_map_event_in_memory_by(|event| {
        if event.sender().as_deref() == Some(own_user_id) { return None }
        let event_id = event.event_id()?.to_owned();
        let relation = extract_relation(event.raw());
        let is_main_message = relation.is_none();
        events.push((event_id, relation));
        is_main_message.then_some(())
    }).await;

    let mut newest_events = Vec::with_capacity(events.len());
    for (event_id, relation) in events {
        newest_events.push((event_id, get_thread_root_event_id(&event_cache, relation).await));
    }
    newest_events
}

/// Returns the root of the thread that an event with the given relation is in, or `None` if it's in the main timeline.
///
/// An edit or a reaction is in the same timeline as the event it's for. For homeservers, deleted messages and deletions
/// are in the main timeline, so they reject read receipts for threads on those.
async fn get_thread_root_event_id(
    event_cache: &RoomEventCache,
    relation: Option<(RelationType, OwnedEventId)>,
) -> Option<OwnedEventId> {
    match relation? {
        (RelationType::Thread, root_event_id) => Some(root_event_id),
        (_, related_event_id) => extract_thread_root(event_cache.find_event(&related_event_id).await.ok()??.raw()),
    }
}

/// Resolves a receipt's target to the nearest event the timeline can display,
/// since receipts can refer to non-visible events like reactions, edits, or redactions.
async fn resolve_receipt_target(
    room: &Room,
    mut event_id: OwnedEventId,
    is_thread_timeline: bool,
) -> OwnedEventId {
    let original = event_id.clone();
    // we only need to iterate over a few links in the chain of reactions/edits, or threaded replies.
    // i picked 5 randomly, but typically just 2 or 3 is sufficient.
    for _ in 0..5 {
        let Ok(event) = room.load_or_fetch_event(&event_id, None).await else { break };
        let Ok(AnySyncTimelineEvent::MessageLike(message_like)) = event.raw().deserialize() else { break };
        let next_target = if let AnySyncMessageLikeEvent::RoomRedaction(SyncRoomRedactionEvent::Original(ev)) = &message_like {
            ev.content.redacts.clone().or_else(|| ev.redacts.clone())
        } else {
            message_like.original_content().and_then(|content| match content.relation() {
                Some(EncryptedRelation::Annotation(annotation)) => Some(annotation.event_id),
                Some(EncryptedRelation::Replacement(replacement)) => Some(replacement.event_id),
                // Things like poll responses and verification steps are hidden as "references".
                // Call notifications are the same, but we can actually jump to them since we display them as an event.
                Some(EncryptedRelation::Reference(reference))
                if !matches!(message_like, AnySyncMessageLikeEvent::RtcNotification(_))
                    => Some(reference.event_id),
                // Thread replies are only hidden in the main room timeline.
                Some(EncryptedRelation::Thread(thread)) if !is_thread_timeline => Some(thread.event_id),
                _ => None,
            })
        };
        let Some(next) = next_target else { break };
        event_id = next;
    }
    if event_id != original {
        log!("Resolved read receipt target {original} to displayable event {event_id}");
    }
    event_id
}

/// Returns an HTML-formatted text preview of the given latest thread reply event.
async fn text_preview_of_latest_thread_reply(
    room: &Room,
    latest_reply_event: &matrix_sdk::deserialized_responses::TimelineEvent,
) -> Option<String> {
    let raw = latest_reply_event.raw();
    let sender_id = raw.get_field::<OwnedUserId>("sender").ok().flatten()?;
    let sender_room_member = match room.get_member_no_sync(&sender_id).await {
        Ok(Some(rm)) if !rm.left_without_profile() => Some(rm),
        _ => room.get_member(&sender_id).await.ok().flatten(),
    };
    let sender_name = sender_room_member.as_ref()
        .and_then(|rm| rm.display_name())
        .unwrap_or(sender_id.as_str());
    let text_preview = text_preview_of_raw_timeline_event(raw, sender_name).unwrap_or_else(|| {
        let event_type = raw.get_field::<String>("type").ok().flatten();
        TextPreview::from((
            event_type.unwrap_or_else(|| "unknown event type".to_string()),
            BeforeText::UsernameWithColon,
        ))
    });
    let preview_str = text_preview.format_with(sender_name, true);
    match utils::replace_linebreaks_separators(&preview_str, true) {
        Cow::Borrowed(_) => Some(preview_str),
        Cow::Owned(replaced) => Some(replaced),
    }
}


/// Returns the timestamp and an HTML-formatted text preview of the given `latest_event`.
///
/// If the sender profile of the event is not yet available, this function will
/// generate a preview using the sender's user ID instead of their display name.
///
/// If the latest event is a poll, `poll` is that same poll with its votes (see [`get_latest_poll()`]),
/// which the preview then includes. The `latest_event_value` doesn't have those.
///
/// A message in a thread gets a "[Thread]" prefix, to tell it apart from messages in the main timeline.
async fn get_latest_event_details(
    latest_event_value: &LatestEventValue,
    poll: Option<&PollData>,
    room: &Room,
) -> Option<LatestEventPreview> {
    let client = &room.client();
    let is_in_thread = matches!(latest_event_value, LatestEventValue::Remote { .. } | LatestEventValue::Local { .. })
        && is_latest_event_in_thread(room).await;
    macro_rules! get_sender_username {
        ($profile:expr, $sender:expr, $is_own:expr) => {{
            match $profile {
                TimelineDetails::Ready(profile) => match profile.display_name.as_deref() {
                    Some(name) => Cow::Borrowed(name),
                    None => Cow::Borrowed($sender.as_str()),
                },
                _ => match if $is_own { own_display_name(client).await } else { None } {
                    Some(name) => Cow::Owned(name),
                    None => Cow::Borrowed($sender.as_str()),
                },
            }
        }};
    }
    let get_text = |content: &TimelineItemContent, sender: &UserId, sender_username: &str| {
        let preview = match poll {
            Some(poll) => text_preview_of_poll_with_votes(poll),
            None => text_preview_of_timeline_item(content, sender, sender_username),
        };
        let text = utils::collapse_html_line_breaks(preview.format_with(sender_username, true));
        if is_in_thread { format!("[Thread] {text}") } else { text }
    };

    match latest_event_value {
        LatestEventValue::None => None,
        LatestEventValue::Remote { timestamp, sender, is_own, profile, content } => {
            // Don't show previews for a message sent by a blocked user.
            // The SDK usually won't give us these, but a cached latest event instance
            // could still be in use by the UI, so this is just an extra precaution.
            if is_user_blocked(sender) {
                return None;
            }
            let sender_username = get_sender_username!(profile, sender, *is_own);
            let text = get_text(content, sender, &sender_username);
            Some(LatestEventPreview { timestamp: Some(*timestamp), text, sender: Some(sender.clone()) })
        }
        LatestEventValue::Local { timestamp, sender, profile, content, state: _ } => {
            // TODO: use the `state` enum to augment the preview text with more details.
            //       Example: "<span color="blue">Sending... {msg}</span>" or
            //                "<span color="red">Failed to send {msg}</span>"
            let is_own = current_user_id().is_some_and(|id| &id == sender);
            let sender_username = get_sender_username!(profile, sender, is_own);
            let text = get_text(content, sender, &sender_username);
            Some(LatestEventPreview { timestamp: Some(*timestamp), text, sender: Some(sender.clone()) })
        }
        LatestEventValue::RemoteInvite { .. } => {
            Some(LatestEventPreview {
                timestamp: None,
                text: String::from("You were invited to this room."),
                sender: None,
            })
        }
    }    
}

/// Returns whether the given room's latest event is in a thread, which the SDK's `LatestEventValue` doesn't say.
///
/// The latest event of an edited message is its newest edit, which isn't in a thread itself,
/// so for an edit we check the message it edits.
async fn is_latest_event_in_thread(room: &Room) -> bool {
    /// The `m.relates_to` field of an event's content.
    #[derive(serde::Deserialize)]
    struct RelatesTo {
        rel_type: RelationType,
        event_id: OwnedEventId,
    }
    let relation = match room.deref().latest_event() {
        BaseLatestEventValue::Remote(event) => extract_relation(event.raw()),
        BaseLatestEventValue::LocalIsSending(local)
        | BaseLatestEventValue::LocalHasBeenSent { value: local, .. }
        | BaseLatestEventValue::LocalCannotBeSent(local) => local.content.raw().0
            .get_field::<RelatesTo>("m.relates_to").ok().flatten()
            .map(|relates_to| (relates_to.rel_type, relates_to.event_id)),
        _ => None,
    };
    match relation {
        Some((RelationType::Thread, _)) => true,
        Some((RelationType::Replacement, edited_event_id)) => {
            let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), room.room_id()).await else { return false };
            event_cache.find_event(&edited_event_id).await.ok().flatten()
                .is_some_and(|edited_event| extract_thread_root(edited_event.raw()).is_some())
        }
        _ => false,
    }
}

/// Handles the given updated latest event for the given room.
///
/// This function sends a `RoomsListUpdate::UpdateLatestEvent`
/// to update the latest event in the RoomsListEntry for the given room.
async fn update_latest_event(room: &Room) {
    let latest_event = room.latest_event().await;
    let poll = get_latest_poll(room, &latest_event).await;
    let latest = get_latest_event_details(&latest_event, poll.as_ref(), room).await;
    if latest.is_none() {
        // Some latest events have no preview, like one from a blocked user, so we leave the current preview as is.
        if room.latest_event_timestamp().is_some() { return }
        // There's no latest event at all if it was deleted, or if the SDK cleared this room's event cache,
        // e.g., after the user blocked someone. If it was cleared, the current preview is still right.
        let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), room.room_id()).await else { return };
        if event_cache.events().await.map_or(true, |events| events.is_empty()) { return }
        // The SDK only considers loaded events, so we load some older ones for it to pick a new latest event from.
        // Automatic back-pagination does this for us, if it's on.
        if room.client().event_cache().is_some_and(|cache| cache.back_pagination_queue().is_none()) {
            let room_id = room.room_id().to_owned();
            Handle::current().spawn(async move {
                if let Err(e) = event_cache.pagination().run_backwards_once(50).await {
                    warning!("Failed to load older events for the preview of room {room_id}: {e:?}");
                }
            });
        }
    }
    // Wait for the previous latest event's task to stop, or else it could still replace this newer preview.
    let old_updater = ALL_JOINED_ROOMS.lock().unwrap()
        .get_mut(room.room_id())
        .and_then(|jrd| jrd.latest_event_updater.take());
    if let Some(task) = old_updater {
        task.abort();
        let _ = task.await;
    }
    enqueue_rooms_list_update(RoomsListUpdate::UpdateLatestEvent {
        room_id: room.room_id().to_owned(),
        latest,
    });
    start_latest_event_updater(room, latest_event);
}

/// Starts the task that updates the given room's preview after it first showed the given latest event, if needed:
/// * If we don't know the event's sender yet, their name replaces their user ID once we've fetched it.
///   The homeserver only tells us about those who sent a room's newest events, but the preview may show
///   an older message, e.g., if others have reacted to it or joined the room since then.
/// * If the event is a poll, see [`latest_poll_subscriber_handler()`].
fn start_latest_event_updater(room: &Room, mut latest_event: LatestEventValue) {
    let is_sender_unknown = matches!(
        latest_event,
        LatestEventValue::Remote { is_own: false, profile: TimelineDetails::Unavailable, .. }
    );
    let poll_id = get_latest_poll_id(room, &latest_event);
    if !is_sender_unknown && poll_id.is_none() {
        return;
    }
    let mut all_joined_rooms = ALL_JOINED_ROOMS.lock().unwrap();
    let Some(jrd) = all_joined_rooms.get_mut(room.room_id()) else { return };
    let room = room.clone();
    jrd.latest_event_updater = Some(Handle::current().spawn(async move {
        if is_sender_unknown && let LatestEventValue::Remote { sender, profile, .. } = &mut latest_event {
            match fetch_member_profile(&room, sender).await {
                Ok(sender_profile) => {
                    *profile = TimelineDetails::Ready(sender_profile);
                    let poll = get_latest_poll(&room, &latest_event).await;
                    enqueue_rooms_list_update(RoomsListUpdate::UpdateLatestEvent {
                        room_id: room.room_id().to_owned(),
                        latest: get_latest_event_details(&latest_event, poll.as_ref(), &room).await,
                    });
                }
                Err(e) => warning!("Failed to fetch the name of {sender} for the preview of room {}: {e}", room.room_id()),
            }
        }
        if let Some(poll_id) = poll_id {
            latest_poll_subscriber_handler(&room, &poll_id, &latest_event).await;
        }
    }));
}

/// Fetches the given member's profile in the given room, once there's a connection.
///
/// Unlike `Room::get_member()`, this doesn't fetch all other members of the room too.
async fn fetch_member_profile(room: &Room, user_id: &UserId) -> Result<Profile> {
    loop {
        let request = get_state_event_for_key::v3::Request::new(
            room.room_id().to_owned(),
            StateEventType::RoomMember,
            user_id.to_string(),
        );
        match room.client().send(request).await.map_err(Error::from) {
            Ok(response) => {
                let member = response.into_content().deserialize_as_unchecked::<RoomMemberEventContent>()?;
                return Ok(Profile {
                    display_name: member.displayname,
                    avatar_url: member.avatar_url,
                    ..Default::default()
                });
            }
            Err(e) => if !wait_to_retry_if_offline(&e).await {
                return Err(e.into());
            }
        }
    }
}

/// If the given latest event of the given room is a poll, this returns that poll's ID.
fn get_latest_poll_id(room: &Room, latest_event: &LatestEventValue) -> Option<OwnedEventId> {
    let (LatestEventValue::Remote { content, .. } | LatestEventValue::Local { content, .. }) = latest_event else { return None };
    if !content.is_poll() {
        return None;
    }
    // Only the base room's version of the latest event includes its ID.
    // There isn't one until the poll has been sent, upon which we update the latest event again.
    let base_latest_event = room.deref().latest_event();
    let poll_id = base_latest_event.event_id()?;
    // The latest event of an edited poll is its newest edit, but its votes are for the poll itself.
    if let BaseLatestEventValue::Remote(event) = &base_latest_event
        && let Some((RelationType::Replacement, edited_poll_id)) = extract_relation(event.raw())
    {
        return Some(edited_poll_id);
    }
    Some(poll_id)
}

/// If the given latest event of the given room is a poll, this returns that poll with its votes.
async fn get_latest_poll(room: &Room, latest_event: &LatestEventValue) -> Option<PollData> {
    let poll_id = get_latest_poll_id(room, latest_event)?;
    load_poll(room, &poll_id).await
}

/// Loads the given poll along with the votes, edits, and end that we've received for it.
///
/// These all come from the SDK's event cache on disk, so this never asks the homeserver for anything.
/// The room's timeline isn't enough, since it only has the newest few events of a room that wasn't opened
/// since the app started, e.g., the last vote but not the poll itself.
///
/// Returns `None` if we don't have the poll, e.g., because it was deleted.
async fn load_poll(room: &Room, poll_id: &EventId) -> Option<PollData> {
    let room_id = room.room_id();
    let power_levels = room.power_levels_or_default().await;
    let result: Result<Option<PollData>> = async {
        let store = match room.client().event_cache_store().lock().await? {
            EventCacheStoreLockState::Clean(store) | EventCacheStoreLockState::Dirty(store) => store,
        };
        let Some(poll) = store.find_event(room_id, poll_id).await? else { return Ok(None) };
        // This comes before the votes, since something else might be loading the missing ones right now.
        let is_missing_votes = has_gap_after(&store, room_id, poll_id).await?;
        // Votes and ends refer to the poll, while edits replace it.
        let relation_types = [RelationType::Reference, RelationType::Replacement];
        let related_events = store.find_event_relations(room_id, poll_id, Some(&relation_types)).await?;
        let poll = PollData::from_events(&poll, related_events.iter().map(|(event, _)| event), &power_levels);
        Ok(poll.map(|poll| PollData { is_missing_votes, ..poll }))
    }.await;
    result.unwrap_or_else(|e| {
        error!("Failed to load the votes of poll {poll_id} in room {room_id}: {e:?}");
        None
    })
}

/// Returns whether we might not have all of the events that came after the given one in the given room.
///
/// A sync only brings a room's newest events, so it leaves a gap if there were more new ones than that,
/// e.g., while the app wasn't running. The gap is there until the events in it get loaded, which the SDK
/// soon does by itself unless the user has turned that off.
async fn has_gap_after(store: &EventCacheStoreLockGuard, room_id: &RoomId, event_id: &EventId) -> Result<bool> {
    let linked_chunk_id = LinkedChunkId::Room(room_id);
    // This returns where the given events are in the room.
    let event_chunk_id = store.filter_duplicated_events(linked_chunk_id, vec![event_id.to_owned()]).await?
        .first()
        .map(|(_, position)| position.chunk_identifier());
    let chunks: HashMap<_, _> = store.load_all_chunks_metadata(linked_chunk_id).await?
        .into_iter()
        .map(|chunk| (chunk.identifier, chunk))
        .collect();
    let newest_chunk = chunks.values().find(|chunk| chunk.next.is_none());
    Ok(std::iter::successors(newest_chunk, |chunk| chunks.get(&chunk.previous?))
        .take_while(|chunk| Some(chunk.identifier) != event_chunk_id)
        // Only a gap has no events.
        .any(|chunk| chunk.num_items == 0))
}

/// Updates a room's preview in the rooms list whenever the poll that it shows changes,
/// e.g., when someone votes in it, or when it's edited or ended.
///
/// The SDK's latest event doesn't change when someone votes in the poll or ends it,
/// so we load the poll again whenever the room gets new events.
async fn latest_poll_subscriber_handler(room: &Room, poll_id: &EventId, latest_event: &LatestEventValue) {
    let room_id = room.room_id();
    let Some((event_cache, _drop_handles)) = get_room_event_cache(&room.client(), room_id).await else { return };
    let mut updates = match event_cache.subscribe().await {
        Ok((_events, updates)) => updates,
        Err(e) => {
            error!("Failed to watch for votes in poll {poll_id} in room {room_id}: {e:?}");
            return;
        }
    };
    let mut shown_text = None;
    loop {
        // Loading the poll once is enough for all updates that we have so far.
        while updates.try_recv().is_ok() {}
        // If the poll was deleted, we're about to get a different latest event, so the preview stays as is until then.
        if let Some(poll) = load_poll(room, poll_id).await
            && let Some(latest) = get_latest_event_details(latest_event, Some(&poll), room).await
            && shown_text.as_ref() != Some(&latest.text)
        {
            shown_text = Some(latest.text.clone());
            enqueue_rooms_list_update(RoomsListUpdate::UpdateLatestEvent {
                room_id: room_id.to_owned(),
                latest: Some(latest),
            });
        }
        loop {
            match updates.recv().await {
                Ok(RoomEventCacheUpdate::UpdateTimelineEvents(_)) | Err(broadcast::error::RecvError::Lagged(_)) => break,
                // Other things don't affect the poll, like read receipts.
                Ok(_) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }
}


/// How long an attachment waits for the homeserver to tell us its max upload size.
const UPLOAD_LIMIT_TIMEOUT: Duration = Duration::from_secs(1);

/// How long an attachment waits for its thumbnail, length, etc. Even big files need much less than that.
const MEDIA_INFO_TIMEOUT: Duration = Duration::from_secs(10);

/// Returns the homeserver's max upload size if `size` exceeds it.
///
/// Returns `None` if the file fits, or if we couldn't determine the limit,
/// in which case we let the homeserver be the judge.
async fn exceeds_upload_limit(size: u64, context: impl std::fmt::Display) -> Option<u64> {
    let Some(client) = get_client() else {
        warning!("Could not fetch homeserver max upload size for {context}: client unavailable; continuing without a local size-limit check.");
        return None;
    };
    let max_upload_size = match client.load_or_fetch_max_upload_size().await {
        Ok(max_upload_size) => max_upload_size,
        Err(e) => {
            warning!("Could not fetch homeserver max upload size for {context}: {e:?}; continuing without a local size-limit check.");
            return None;
        }
    };
    matrix_sdk::ruma::UInt::try_from(size)
        .map(|size| size > max_upload_size)
        .unwrap_or(true)
        .then(|| max_upload_size.into())
}

/// Uploads the given image so that it can be used as an avatar, returning its MXC URI.
///
/// Upon failure, this returns a message that explains why, e.g., if it's over the homeserver's upload limit.
pub async fn upload_avatar_image(client: &Client, file_data: &FileUploadMetadata) -> Result<OwnedMxcUri, String> {
    let name = file_data.file_name();
    let size = utils::format_decimal_file_size(file_data.size);
    log!("Uploading avatar image {name} ({} bytes)...", file_data.size);
    if let Some(max_size) = exceeds_upload_limit(file_data.size, "the new avatar").await {
        return Err(format!(
            "\"{name}\" is {size}, over your homeserver's {} upload limit. \
             Please choose a smaller image.",
            utils::format_decimal_file_size(max_size),
        ));
    }
    let data = tokio::fs::read(file_data.path()).await.map_err(|e| {
        error!("Failed to read avatar image {name}: {e:?}");
        format!("Couldn't read \"{name}\": {}", stringify_io_error(&e))
    })?;
    let content_type: Mime = file_data.mime_type.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM);
    client.media().upload(&content_type, data, None).await
        .map(|response| response.content_uri)
        .map_err(|e| avatar_rejection_message(&e, &size, &file_data.mime_type))
}

/// Logs an error from uploading or setting an avatar, and returns a message explaining it to the user.
fn avatar_rejection_message(error: &matrix_sdk::Error, size: &str, mime_type: &str) -> String {
    error!("Failed to upload an avatar ({size}, {mime_type}): {error:?}");
    let status_code = error.as_client_api_error().map(|e| e.status_code.as_u16());
    match status_code {
        Some(403) => format!(
            "Your homeserver refused this avatar ({size}, {mime_type}). It may be too large, \
             or your server may not allow that image type. \
             Try a smaller image file, or a common format like PNG/JPEG."
        ),
        Some(413) => format!(
            "This image ({size}) is too large for your homeserver. Please choose a smaller one."
        ),
        _ => format!("Failed to upload avatar: {}", explain_matrix_error(error)),
    }
}

/// Returns an ordered list of rooms/spaces that the client knows about that match the given `query`.
///
/// The order is as follows:
/// 1. membership state of the room/space: joined rooms first, then invited, then knocked, then left, then banned.
/// 2. The field that actually matched: room name first, then canonical alias, then alternate aliases.
///    * For each of these fields, an exact match will be ranked above a partial match
///
/// Direct rooms / DMs are excluded from matching.
async fn rank_matching_rooms(client: &Client, query: &str) -> Vec<MentionItem> {
    let query = query.to_lowercase();
    let mut all_matches: Vec<((u8, u8, MatchQuality), String, RoomMentionCandidate)> = Vec::new();

    for room in client.rooms() {
        if room.is_direct().await.unwrap_or(false) {
            continue;
        }
        let room_state: u8 = match room.state() {
            RoomState::Joined  => 0,
            RoomState::Invited => 1,
            RoomState::Knocked => 2,
            RoomState::Left    => 3,
            RoomState::Banned  => 4,
        };

        let canonical = room.canonical_alias();
        let alt_aliases = room.alt_aliases();
        let room_name_id = RoomNameId::new(
            get_name_or_alias(
                room.cached_display_name().or_else(|| room.name().map(RoomDisplayName::Named)),
                canonical.as_deref(),
                &alt_aliases,
            ),
            room.room_id().to_owned(),
            room.is_space(),
        );

        // we give room name the highest order (0), then canonical alias (1), then other aliases (2)
        let Some((matched_field, quality)) = room_name_id.name_for_search()
            .map(|name| (0u8, MatchQuality::of(&name.to_lowercase(), &query)))
            .filter(|(_, q)| q.is_match())
            .or_else(|| canonical.as_ref()
                .map(|c| (1, MatchQuality::of(&alias_localpart(c).to_lowercase(), &query)))
                .filter(|(_, q)| q.is_match()))
            .or_else(|| alt_aliases.iter()
                .map(|a| MatchQuality::of(&alias_localpart(a).to_lowercase(), &query))
                .filter(|q| q.is_match())
                .min()
                .map(|q| (2, q)))
        else {
            continue;
        };

        all_matches.push((
            (room_state, matched_field, quality),
            room_name_id.to_string().to_lowercase(),
            RoomMentionCandidate {
                room_avatar: RoomAvatar::new(&room_name_id, room.avatar_url(), &room.heroes().await),
                room_name_id,
                alias: canonical,
                is_space: room.is_space(),
                is_invite: room.state() == RoomState::Invited,
            },
        ));
    }

    all_matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    // now that it's sorted, remove the other info that was only used for sorting.
    all_matches.into_iter().map(|(_, _, c)| MentionItem::Room(c)).collect()
}


/// A request to search backwards for a specific event in a room's timeline.
pub struct BackwardsPaginateUntilEventRequest {
    /// Identifies this search, so retrying the same event still counts as a new request.
    ///
    /// The subscriber checks this even when the watch channel combines several notifications.
    request_id: u64,
    /// The room whose timeline should be searched.
    pub room_id: OwnedRoomId,
    /// The event the user wants to find and jump to.
    pub target_event_id: OwnedEventId,
    /// The index in the timeline where a backwards search should begin.
    pub starting_index: usize,
    /// The number of items in the timeline at the time of the request,
    /// which is used to detect if the timeline has changed since the request was made,
    /// meaning that the `starting_index` can no longer be relied upon.
    pub current_tl_len: usize,
}

impl BackwardsPaginateUntilEventRequest {
    /// Creates a search request with a fresh ID, even when retrying the same event.
    ///
    /// `starting_index` and `current_tl_len` describe the items already searched by the UI.
    /// If the length has changed, the subscriber searches the whole current list instead.
    pub fn new(
        room_id: OwnedRoomId,
        target_event_id: OwnedEventId,
        starting_index: usize,
        current_tl_len: usize,
    ) -> Self {
        static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(0);
        Self {
            request_id: NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed),
            room_id,
            target_event_id,
            starting_index,
            current_tl_len,
        }
    }
}

/// Watches the given room's pinned messages by creating a new timeline instance
/// that is focused on its pinned events.
///
/// Emits a [`PinnedMessagesAction::Updated`] action initially upon a new subscriber,
/// and also whenever the pinned messages list changes, or whenever the given
/// `resend_notifier` is notified (which gets notified by UI widgets).
async fn pinned_messages_subscriber_handler(
    room: Room,
    resend_notifier: Arc<Notify>,
) {
    let room_id = room.room_id().to_owned();
    let load = async {
        let timeline = room.timeline_builder()
            .with_focus(TimelineFocus::PinnedEvents)
            .track_read_marker_and_receipts(TimelineReadReceiptTracking::Disabled)
            .build()
            .await?;
        let client = room.client();
        let event_cache = client.event_cache().ok_or(matrix_sdk_ui::timeline::Error::EventCacheIsDisabled)?;
        let (pinned_events_cache, _) = event_cache.pinned_events(&room_id).await?;
        Ok((timeline, pinned_events_cache.unavailable_events()))
    };
    let (timeline, mut unavailable_events_stream) = match load.await {
        Ok(loaded) => loaded,
        Err(error) => {
            error!("Failed to create the pinned events timeline for room {room_id}: {error}");
            Cx::post_action(PinnedMessagesAction::Failed { room_id, error: stringify_timeline_load_error(&error).to_owned() });
            return;
        }
    };

    // The timeline has the pinned events it could load in chronological order,
    // but we show them in the order they were pinned, most recent first.
    let in_pin_order = |pinned_event_ids: &[OwnedEventId], items: &Vector<Arc<TimelineItem>>| -> Arc<Vec<Arc<TimelineItem>>> {
        Arc::new(pinned_event_ids.iter()
            .rev()
            .filter_map(|event_id| items.iter().find(|item|
                item.as_event().and_then(|ev| ev.event_id()) == Some(&**event_id)
            ))
            .cloned()
            .collect()
        )
    };

    let (mut items, timeline_stream) = timeline.subscribe().await;
    let pinned_event_ids_stream = room.pinned_event_ids_stream();
    pin_mut!(timeline_stream, pinned_event_ids_stream);
    let mut pinned_event_ids = room.pinned_event_ids().unwrap_or_default();
    let mut messages = in_pin_order(&pinned_event_ids, &items);
    let mut unavailable_events = unavailable_events_stream.get();
    let mut should_post = true; // always send an initial update

    loop {
        if should_post {
            let can_unpin = UserPowerLevels::from_room(&room, room.own_user_id()).await
                .is_some_and(|power_levels| power_levels.can_pin());
            Cx::post_action(PinnedMessagesAction::Updated {
                room_id: room_id.clone(),
                messages: messages.clone(),
                num_pinned: pinned_event_ids.len(),
                unavailable: pinned_event_ids.iter()
                    .filter(|event_id| unavailable_events.contains(event_id))
                    .cloned()
                    .collect(),
                can_unpin,
            });
        }

        should_post = tokio::select! {
            biased;

            batch = timeline_stream.next() => {
                let Some(batch) = batch else { break };
                for diff in batch {
                    diff.apply(&mut items);
                }
                messages = in_pin_order(&pinned_event_ids, &items);
                true
            }

            new_unavailable_events = unavailable_events_stream.next() => {
                let Some(new_unavailable_events) = new_unavailable_events else { break };
                unavailable_events = new_unavailable_events;
                true
            }

            new_pinned_event_ids = pinned_event_ids_stream.next() => {
                let Some(new_pinned_event_ids) = new_pinned_event_ids else { break };
                // This stream receive updates on ANY room info change,
                // not just its pinned events, so double check the pinned event IDs.
                let is_changed = new_pinned_event_ids != pinned_event_ids;
                if is_changed {
                    pinned_event_ids = new_pinned_event_ids;
                    messages = in_pin_order(&pinned_event_ids, &items);
                }
                is_changed
            }

            // If we were notified, that means the UI requested a fresh update of the
            // pinned messages list for this room, so we need to emit the list again.
            // This also happens when our power levels change, which could affect `can_unpin`.
            _ = resend_notifier.notified() => true,
        };
    }
}


/// The kinds of room data that widgets can subscribe to; see [`MatrixRequest::SubscribeToRoomData`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomDataKind {
    /// Posts a [`PinnedMessagesAction`] right away, and whenever the pinned messages change
    /// or the user's can-pin power level changes.
    PinnedMessages,
    /// Posts a [`ThreadsListAction`](crate::room::threads_list::ThreadsListAction)
    /// once the first page of threads loads, and whenever the threads change.
    Threads,
    /// Posts a [`RoomInfoAction`](crate::room::room_info::RoomInfoAction) for the room's info
    /// and another one for its notification modes, right away and whenever either one changes.
    RoomInfo,
}

/// A task that watches some of a room's data while any widgets show it (or saved it), e.g., its pinned messages.
struct RoomDataSubscriber<L = ()> {
    /// The subscriptions to this data, held by the widgets showing it or by their saved states.
    subscribers: HashSet<WidgetUid>,
    /// Asks the task to post its data again, e.g., for a new subscriber.
    resend_notifier: Arc<Notify>,
    /// Sends the task the requests that only its kind of data has, e.g., to load more threads.
    requests: L,
    /// The async subscriber task.
    task: JoinHandle<()>,
}
impl<L> Drop for RoomDataSubscriber<L> {
    fn drop(&mut self) {
        self.task.abort();
    }
}


/// Adds or removes the given subscriber to the room data in `room_data_subscriber`.
///
/// The first subscriber starts the task via `start`, which gets the resend notifier
/// that subscribers should use to ask for the data to be posted again.
/// The last subscriber to unsubscribe stops the task.
fn add_or_remove_room_data_subscriber<L>(
    room_data_subscriber: &mut Option<RoomDataSubscriber<L>>,
    subscriber: WidgetUid,
    subscribe: bool,
    start: impl FnOnce(Arc<Notify>) -> (L, JoinHandle<()>),
) {
    if !subscribe {
        if let Some(s) = room_data_subscriber.as_mut()
            && s.subscribers.remove(&subscriber)
            && s.subscribers.is_empty()
        {
            *room_data_subscriber = None;
        }
        return;
    }
    match room_data_subscriber.as_mut() {
        Some(s) if !s.task.is_finished() => {
            s.subscribers.insert(subscriber);
            s.resend_notifier.notify_one();
        }
        _ => {
            // Start watching this room's data, e.g., once again after it failed to load.
            let mut subscribers = room_data_subscriber.take()
                .map(|mut s| std::mem::take(&mut s.subscribers))
                .unwrap_or_default();
            subscribers.insert(subscriber);
            let resend_notifier = Arc::new(Notify::new());
            let (requests, task) = start(resend_notifier.clone());
            *room_data_subscriber = Some(RoomDataSubscriber { subscribers, resend_notifier, requests, task });
        }
    }
}


/// Whether to enable verbose logging of all timeline diff updates.
const LOG_TIMELINE_DIFFS: bool = cfg!(feature = "log_timeline_diffs");
/// Whether to enable verbose logging of all room list service diff updates.
const LOG_ROOM_LIST_DIFFS: bool = cfg!(feature = "log_room_list_diffs");

/// Sends one catch-up item list if updates arrived while the timeline was closed.
///
/// On success, clears `has_unsent_changes` and `has_unsent_reset`. If the UI receiver is
/// gone, returns `false` and leaves both flags set. Returns `true` when nothing needs sending.
fn send_pending_timeline_items_to_ui(
    sender: &crossbeam_channel::Sender<TimelineUpdate>,
    items: &Vector<Arc<TimelineItem>>,
    has_unsent_changes: &mut bool,
    has_unsent_reset: &mut bool,
) -> bool {
    if !*has_unsent_changes {
        return true;
    }
    if sender.send(TimelineUpdate::NewItems {
        new_items: items.clone(),
        changed_indices: 0..items.len(),
        clear_cache: true,
        was_timeline_reset: *has_unsent_reset,
        is_append: false,
        num_unchanged_at_end: 0,
    }).is_err() {
        return false;
    }
    *has_unsent_changes = false;
    *has_unsent_reset = false;
    true
}

/// Sends the current index of a found event so the UI can jump to it.
///
/// Consumes `found_target` and checks its index against `items`, searching again if it moved.
/// Returns `false` only if sending fails; a missing target or an event that disappeared
/// needs no update and returns `true`.
fn send_found_event_to_ui(
    sender: &crossbeam_channel::Sender<TimelineUpdate>,
    items: &Vector<Arc<TimelineItem>>,
    found_target: &mut Option<(usize, OwnedEventId)>,
) -> bool {
    let Some((previous_index, target_event_id)) = found_target.take() else { return true };
    let index = if items.get(previous_index)
        .and_then(|item| item.as_event())
        .is_some_and(|event| event.event_id() == Some(target_event_id.as_ref()))
    {
        Some(previous_index)
    } else {
        index_of_event(items, &target_event_id, items.len(), usize::MAX)
    };
    let Some(index) = index else {
        return true;
    };
    sender.send(TimelineUpdate::TargetEventFound { target_event_id, index }).is_ok()
}

/// Sends a page's items, any found event, and then its success or error, in that order.
///
/// Sending the items first lets the UI finish processing them before it decides whether
/// to hide the loader or ask for another page. This also sends any items obtained before
/// an error. `is_append` and `num_unchanged_at_end` preserve scroll and redraw behavior.
/// Returns `false` if the UI receiver is gone.
fn send_pagination_result_to_ui(
    sender: &crossbeam_channel::Sender<TimelineUpdate>,
    items: &Vector<Arc<TimelineItem>>,
    found_target: &mut Option<(usize, OwnedEventId)>,
    direction: PaginationDirection,
    result: Result<bool, matrix_sdk_ui::timeline::Error>,
    is_append: bool,
    num_unchanged_at_end: usize,
) -> bool {
    if sender.send(TimelineUpdate::NewItems {
        new_items: items.clone(),
        changed_indices: 0..items.len(),
        clear_cache: true,
        // The old stream may contain a timeline reset we haven't read yet.
        // The result below tells the UI whether these items reach the start.
        was_timeline_reset: direction == PaginationDirection::Backwards,
        is_append,
        num_unchanged_at_end,
    }).is_err() || !send_found_event_to_ui(sender, items, found_target) {
        return false;
    }
    let update = match result {
        Ok(is_fully_paginated) => TimelineUpdate::PaginationCompleted { is_fully_paginated, direction },
        Err(error) => TimelineUpdate::PaginationError { error, direction },
    };
    sender.send(update).is_ok()
}

/// Handles a timeline's item updates, page requests, and event searches on one async task.
///
/// Starts when a room or thread is first opened or paginated. Only one page runs at a time,
/// and its items are sent to the UI before its result. While the view is closed, ordinary
/// item updates are saved for a catch-up update when it reopens.
async fn timeline_subscriber_handler(
    timeline: Arc<Timeline>,
    timeline_update_sender: crossbeam_channel::Sender<TimelineUpdate>,
    request_sender: TimelineRequestSender,
    mut request_receiver: watch::Receiver<TimelineRequest>,
    thread_root_event_id: Option<OwnedEventId>,
) {
    /// An inner function that searches the given new timeline items for a target event.
    ///
    /// If the target event is found, it is removed from the `target_event_id_opt` and returned,
    /// along with the index/position of that event in the given iterator of new items.
    fn find_target_event<'a>(
        target_event_id_opt: &mut Option<OwnedEventId>,
        mut new_items_iter: impl Iterator<Item = &'a Arc<TimelineItem>>,
    ) -> Option<(usize, OwnedEventId)> {
        let found_index = target_event_id_opt
            .as_ref()
            .and_then(|target_event_id| new_items_iter
                .position(|new_item| new_item
                    .as_event()
                    .is_some_and(|new_ev| new_ev.event_id() == Some(target_event_id))
                )
            );

        if let Some(index) = found_index {
            target_event_id_opt.take().map(|ev| (index, ev))
        } else {
            None
        }
    }


    let room_id = timeline.room().room_id().to_owned();
    log!("Starting timeline subscriber for room {room_id}, thread {thread_root_event_id:?}...");
    // We send these before the first items, so that the UI never shows any images that should be hidden.
    let (media_rules, mut new_media_rules) = observe_room_media_rules(timeline.room()).await;
    if timeline_update_sender.send(TimelineUpdate::MediaRules(media_rules)).is_err() {
        return;
    }
    // Likewise, a message that a keyword highlighted shows its keywords right away.
    let (keyword_rules, mut new_keyword_rules) = observe_keyword_rules(&timeline.room().client()).await;
    if timeline_update_sender.send(TimelineUpdate::KeywordRules(keyword_rules)).is_err() {
        return;
    }
    let (mut timeline_items, initial_subscriber) = timeline.subscribe().await;
    let mut subscriber: TimelineItemsStream = Box::pin(initial_subscriber);
    log!("Received initial timeline update of {} items for room {room_id}, thread {thread_root_event_id:?}.", timeline_items.len());

    if timeline_update_sender.send(TimelineUpdate::FirstUpdate {
        initial_items: timeline_items.clone(),
    }).is_err() {
        log!("Timeline for room {room_id}, thread {thread_root_event_id:?} was closed or recreated \
            before its first update; ending this subscriber task.");
        return;
    }
    SignalToUI::set_ui_signal();
    submit_async_request(MatrixRequest::GetUnsentChanges {
        timeline_kind: TimelineKind::new(room_id.clone(), thread_root_event_id.clone()),
    });

    // the event ID to search for while loading previous items into the timeline.
    let mut target_event_id = None;
    // Keep the UI's selected target separate from the pending search, which is
    // consumed when found. Unrelated watch changes must not restart a found search.
    let mut requested_target_request = None;
    // the timeline index and event ID of the target event, if it has been found.
    let mut found_target_event_id: Option<(usize, OwnedEventId)> = None;

    // Whether this timeline is currently open in the UI.
    // Room-list prepagination can start this task before the timeline is opened.
    let mut is_timeline_open = request_receiver.borrow().is_timeline_open;
    // Whether any update changes have arrived since this timeline was last closed,
    // meaning that we need to send an cumulative update when the timeline gets re-opened.
    let mut has_unsent_changes = false;
    let mut has_unsent_reset = false;
    let mut pending_pagination = Vec::new();
    let mut pagination: Option<TimelinePaginationOperation> = None;
    // The latest upload progress that was sent to the UI: `(item index, percent)`.
    let mut latest_progress_update: Option<(usize, usize)> = None;
    // The items that get dropped from the timeline, once the UI shows it.
    let mut dropped_items = None;

    loop {
        if is_timeline_open && dropped_items.is_none() {
            dropped_items = Some(timeline.subscribe_to_dropped_items().await);
        }
        if pagination.is_none() && !pending_pagination.is_empty() {
            let request = pending_pagination.remove(0);
            pagination = Some(TimelinePaginationOperation::new(timeline.clone(), request));
            if timeline_update_sender.send(TimelineUpdate::PaginationRunning(request.direction)).is_err() {
                return;
            }
            SignalToUI::set_ui_signal();
        }
        let poll_pagination = pagination.is_some();
        tokio::select! {
        // we should check for new requests before handling new timeline updates,
        // because the request might influence how we handle a timeline update.
        biased;

        // Handle updates to the current backwards pagination requests.
        Ok(()) = request_receiver.changed() => {
            let prev_target_request = requested_target_request.clone();
            let (now_open, new_request_details) = {
                let req = request_receiver.borrow_and_update();
                let details = req.backwards_paginate.iter()
                    .find_map(|r| r.room_id
                        .eq(&room_id)
                        .then(|| (r.request_id, r.target_event_id.clone(), r.starting_index, r.current_tl_len))
                    );
                (req.is_timeline_open, details)
            };
            let mut new_pagination = Vec::new();
            request_sender.send_if_modified(|request| {
                new_pagination = std::mem::take(&mut request.pending_pagination);
                false
            });
            for request in new_pagination {
                if !pagination.as_ref().is_some_and(|operation| operation.covers(request)) {
                    enqueue_pagination(&mut pending_pagination, request);
                }
            }
            requested_target_request = new_request_details.as_ref().map(|(request_id, ev, ..)| (*request_id, ev.clone()));
            if requested_target_request != prev_target_request {
                target_event_id = requested_target_request.as_ref().map(|(_, ev)| ev.clone());
                found_target_event_id = None;
            }

            // When the room is shown again, send the current items if they
            // changed while it was closed.
            if now_open && !is_timeline_open && has_unsent_changes {
                if !send_pending_timeline_items_to_ui(&timeline_update_sender, &timeline_items, &mut has_unsent_changes, &mut has_unsent_reset)
                    || !send_found_event_to_ui(&timeline_update_sender, &timeline_items, &mut found_target_event_id)
                {
                    return;
                }
                SignalToUI::set_ui_signal();
            }
            is_timeline_open = now_open;

            // If we received a new request, start searching backwards for the target event.
            if let Some((request_id, new_target_event_id, starting_index, current_tl_len)) = new_request_details {
                if prev_target_request.as_ref() != Some(&(request_id, new_target_event_id.clone())) {
                    let starting_index = if current_tl_len == timeline_items.len() {
                        starting_index
                    } else {
                        // The timeline has changed since the request was made, so we can't rely on the `starting_index`.
                        // Instead, we have no choice but to start from the end of the timeline.
                        timeline_items.len()
                    };
                    // log!("Received new request to search for event {new_target_event_id} in room {room_id}, thread {thread_root_event_id:?} starting from index {starting_index} (tl len {}).", timeline_items.len());
                    // Search backwards for the target event in the timeline, starting from the given index.
                    if let Some(target_event_tl_index) = index_of_event(&timeline_items, &new_target_event_id, starting_index, usize::MAX) {
                        // log!("Found existing target event {new_target_event_id} in room {room_id}, thread {thread_root_event_id:?} at index {target_event_tl_index}.");

                        // Nice! We found the target event in the current timeline items,
                        // so there's no need to actually proceed with backwards pagination;
                        // thus, we can clear the locally-tracked target event ID.
                        target_event_id = None;
                        found_target_event_id = None;
                        if !send_pending_timeline_items_to_ui(&timeline_update_sender, &timeline_items, &mut has_unsent_changes, &mut has_unsent_reset) {
                            return;
                        }
                        if timeline_update_sender.send(
                            TimelineUpdate::TargetEventFound {
                                target_event_id: new_target_event_id.clone(),
                                index: target_event_tl_index,
                            }
                        ).is_err() {
                            log!("Timeline for room {room_id}, thread {thread_root_event_id:?} was closed \
                                or recreated; ending this subscriber task.");
                            return;
                        }
                        // Send a Makepad-level signal to update this room's timeline UI view.
                        SignalToUI::set_ui_signal();
                    }
                    else {
                        log!("Target event not in timeline. Starting backwards pagination \
                            in room {room_id}, thread {thread_root_event_id:?} to find target event \
                            {new_target_event_id} starting from index {starting_index}.",
                        );
                        // If we didn't find the target event in the current timeline items,
                        // we need to start loading previous items into the timeline.
                        let request = TimelinePaginationRequest { num_events: 50, direction: PaginationDirection::Backwards };
                        if !pagination.as_ref().is_some_and(|operation| operation.covers(request)) {
                            enqueue_pagination(&mut pending_pagination, request);
                        }
                    }
                }
            }
        }

        Some(media_rules) = new_media_rules.next() => {
            enqueue_rooms_list_update(RoomsListUpdate::UpdateMediaRules { room_id: room_id.clone(), media_rules });
            if timeline_update_sender.send(TimelineUpdate::MediaRules(media_rules)).is_err() {
                return;
            }
            SignalToUI::set_ui_signal();
        }

        Some(keyword_rules) = new_keyword_rules.next() => {
            if timeline_update_sender.send(TimelineUpdate::KeywordRules(keyword_rules)).is_err() {
                return;
            }
            SignalToUI::set_ui_signal();
        }

        // Keep polling pagination alongside timeline updates; awaiting it inside the
        // request branch would prevent live messages from arriving.
        page = async {
            pagination.as_mut().unwrap().future.as_mut().await
        }, if poll_pagination => {
            let operation = pagination.take().unwrap();
            // The SDK returns the current items and their new update stream together.
            // Replace the old stream so we don't apply its queued changes to this list.
            // New messages may also have arrived while we loaded older ones.
            // Keep the usual scroll-to-bottom and unread-badge behavior for them.
            let is_append = is_timeline_open && timeline_items.back().is_some_and(|tail| {
                page.items.iter().position(|item| item.unique_id() == tail.unique_id())
                    .is_some_and(|index| index + 1 < page.items.len())
            });
            let num_unchanged_at_end = if has_unsent_changes { 0 } else {
                timeline_items.iter().rev().zip(page.items.iter().rev())
                    .take_while(|(old, new)| Arc::ptr_eq(old, new)).count()
            };
            timeline_items = page.items;
            subscriber = page.subscription;
            if let Some((_, event_id)) = found_target_event_id.take() {
                target_event_id = Some(event_id);
            }
            found_target_event_id = find_target_event(&mut target_event_id, timeline_items.iter());
            if !send_pagination_result_to_ui(&timeline_update_sender, &timeline_items,
                &mut found_target_event_id, operation.request.direction, page.result, is_append, num_unchanged_at_end)
            {
                return;
            }
            has_unsent_changes = false;
            has_unsent_reset = false;
            SignalToUI::set_ui_signal();
        }

        // Handle item updates while pagination is running, and between requests.
        batch = subscriber.next() => {
            let Some(batch) = batch else { break };
            let mut num_updates = 0;
            let mut index_of_first_change = usize::MAX;
            let mut index_of_last_change = usize::MIN;
            // whether to clear the entire cache of drawn items
            let mut clear_cache = false;
            let mut was_timeline_reset = false;
            // whether the changes include items being appended to the end of the timeline
            let mut is_append = false;
            // the (index, percent) of the last upload progress tick in this batch
            let mut latest_progress_updates = None;
            let mut num_progress_updates = 0;
            // how many items at the end of the timeline this batch didn't touch, though they may have moved
            let mut num_unchanged_at_end = timeline_items.len();

            for diff in batch {
                num_updates += 1;
                match diff {
                    VectorDiff::Append { values } => {
                        num_unchanged_at_end = 0;
                        let _values_len = values.len();
                        index_of_first_change = min(index_of_first_change, timeline_items.len());
                        timeline_items.extend(values);
                        index_of_last_change = max(index_of_last_change, timeline_items.len());
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff Append {_values_len}. Changes: {index_of_first_change}..{index_of_last_change}"); }
                        is_append = true;
                    }
                    VectorDiff::Clear => {
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff Clear"); }
                        num_unchanged_at_end = 0;
                        clear_cache = true;
                        was_timeline_reset = true;
                        timeline_items.clear();
                    }
                    VectorDiff::PushFront { value } => {
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff PushFront"); }
                        if let Some((index, _ev)) = found_target_event_id.as_mut() {
                            *index += 1; // account for this new `value` being prepended.
                        } else {
                            found_target_event_id = find_target_event(&mut target_event_id, std::iter::once(&value));
                        }

                        clear_cache = true;
                        timeline_items.push_front(value);
                    }
                    VectorDiff::PushBack { value } => {
                        num_unchanged_at_end = 0;
                        index_of_first_change = min(index_of_first_change, timeline_items.len());
                        timeline_items.push_back(value);
                        index_of_last_change = max(index_of_last_change, timeline_items.len());
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff PushBack. Changes: {index_of_first_change}..{index_of_last_change}"); }
                        is_append = true;
                    }
                    VectorDiff::PopFront => {
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff PopFront"); }
                        num_unchanged_at_end = num_unchanged_at_end.min(timeline_items.len().saturating_sub(1));
                        clear_cache = true;
                        timeline_items.pop_front();
                        if let Some((i, _ev)) = found_target_event_id.as_mut() {
                            *i = i.saturating_sub(1); // account for the first item being removed.
                        }
                        // This doesn't affect whether we should reobtain the latest event.
                    }
                    VectorDiff::PopBack => {
                        num_unchanged_at_end = 0;
                        timeline_items.pop_back();
                        index_of_first_change = min(index_of_first_change, timeline_items.len());
                        index_of_last_change = usize::MAX;
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff PopBack. Changes: {index_of_first_change}..{index_of_last_change}"); }
                    }
                    VectorDiff::Insert { index, value } => {
                        num_unchanged_at_end = num_unchanged_at_end.min(timeline_items.len().saturating_sub(index));
                        if index == 0 {
                            clear_cache = true;
                        } else {
                            index_of_first_change = min(index_of_first_change, index);
                            index_of_last_change = usize::MAX;
                        }
                        if index >= timeline_items.len() {
                            is_append = true;
                        }

                        if let Some((i, _ev)) = found_target_event_id.as_mut() {
                            // account for this new `value` being inserted before the previously-found target event's index.
                            if index <= *i {
                                *i += 1;
                            }
                        } else {
                            found_target_event_id = find_target_event(&mut target_event_id, std::iter::once(&value))
                                .map(|(i, ev)| (i + index, ev));
                        }

                        timeline_items.insert(index, value);
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff Insert at {index}. Changes: {index_of_first_change}..{index_of_last_change}"); }
                    }
                    VectorDiff::Set { index, value } => {
                        // The way that the sdk provides progress updates for an upload/message being sent
                        // is by delivering a `Set` diff here, which replaces the local echo with an updated
                        // version of itself. When that happens, we only need to update the progress value in the UI.
                        if let Some(old_txn_id) = timeline_items.get(index).and_then(|old| old.as_event()?.transaction_id())
                            && let Some(new_event) = value.as_event()
                            && new_event.transaction_id() == Some(old_txn_id)
                            && let Some(EventSendState::NotSentYet { progress: Some(p) }) = new_event.send_state()
                        {
                            let percent = upload_percent(p.progress.current, p.progress.total) as usize;
                            latest_progress_updates = Some((index, percent));
                            num_progress_updates += 1;
                        }

                        num_unchanged_at_end = num_unchanged_at_end.min(timeline_items.len().saturating_sub(index + 1));
                        index_of_first_change = min(index_of_first_change, index);
                        index_of_last_change  = max(index_of_last_change, index.saturating_add(1));
                        timeline_items.set(index, value);
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff Set at {index}. Changes: {index_of_first_change}..{index_of_last_change}"); }
                    }
                    VectorDiff::Remove { index } => {
                        num_unchanged_at_end = num_unchanged_at_end.min(timeline_items.len().saturating_sub(index + 1));
                        if index == 0 {
                            clear_cache = true;
                        } else {
                            index_of_first_change = min(index_of_first_change, index.saturating_sub(1));
                            index_of_last_change = usize::MAX;
                        }
                        if let Some((i, _ev)) = found_target_event_id.as_mut() {
                            // account for an item being removed before the previously-found target event's index.
                            if index <= *i {
                                *i = i.saturating_sub(1);
                            }
                        }
                        timeline_items.remove(index);
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff Remove at {index}. Changes: {index_of_first_change}..{index_of_last_change}"); }
                    }
                    VectorDiff::Truncate { length } => {
                        num_unchanged_at_end = 0;
                        if length == 0 {
                            clear_cache = true;
                        } else {
                            index_of_first_change = min(index_of_first_change, length.saturating_sub(1));
                            index_of_last_change = usize::MAX;
                        }
                        timeline_items.truncate(length);
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff Truncate to length {length}. Changes: {index_of_first_change}..{index_of_last_change}"); }
                    }
                    VectorDiff::Reset { values } => {
                        if LOG_TIMELINE_DIFFS { log!("timeline_subscriber: room {room_id}, thread {thread_root_event_id:?} diff Reset, new length {}", values.len()); }
                        // Every item is replaced, so any index we already found is stale.
                        if let Some((_i, ev)) = found_target_event_id.take() {
                            target_event_id = Some(ev);
                        }
                        found_target_event_id = find_target_event(&mut target_event_id, values.iter());
                        num_unchanged_at_end = 0;
                        clear_cache = true; // we must assume all items have changed.
                        was_timeline_reset = true;
                        timeline_items = values;
                    }
                }
            }
            // A reset, removal, append or replacement can invalidate an earlier
            // match, or reveal the target without a prepend. Check the final batch
            // snapshot before reporting a result or a terminal pagination state.
            if let Some((index, event_id)) = found_target_event_id.as_mut() {
                if let Some(current_index) = timeline_items.iter().position(|item| {
                    item.as_event().is_some_and(|event| event.event_id() == Some(event_id.as_ref()))
                }) {
                    *index = current_index;
                } else {
                    target_event_id = Some(event_id.clone());
                    found_target_event_id = None;
                }
            }
            if found_target_event_id.is_none() {
                found_target_event_id = find_target_event(&mut target_event_id, timeline_items.iter());
            }
            let is_progress_only = num_progress_updates == num_updates;

            if num_updates > 0 {
                // Handle the case where back pagination inserts items at the beginning of the timeline
                // (meaning the entire timeline needs to be re-drawn),
                // but there is a virtual event at index 0 (e.g., a day divider).
                // When that happens, we want the RoomScreen to treat this as if *all* events changed.
                if index_of_first_change == 1 && timeline_items.front().and_then(|item| item.as_virtual()).is_some() {
                    index_of_first_change = 0;
                    clear_cache = true;
                }

                let changed_indices = index_of_first_change..index_of_last_change;

                if LOG_TIMELINE_DIFFS {
                    log!("timeline_subscriber: applied {num_updates} updates for room {room_id}, thread {thread_root_event_id:?}, timeline now has {} items. is_append? {is_append}, clear_cache? {clear_cache}. Changes: {changed_indices:?}.", timeline_items.len());
                }
                // Only send updates to the UI while this timeline is open.
                // While it's closed, we process the updates locally until it is re-opened again.
                if is_timeline_open {
                    // Only send a progress-change update if it's actually different than before.
                    let ui_needs_update = !is_progress_only
                        || latest_progress_updates != latest_progress_update;
                    if ui_needs_update {
                        let update = if is_progress_only {
                            latest_progress_update = latest_progress_updates;
                            TimelineUpdate::LocalEchoProgress { new_items: timeline_items.clone() }
                        } else {
                            TimelineUpdate::NewItems {
                                new_items: timeline_items.clone(),
                                changed_indices,
                                clear_cache,
                                was_timeline_reset,
                                is_append,
                                num_unchanged_at_end,
                            }
                        };
                        if timeline_update_sender.send(update).is_err() {
                            log!("Timeline for room {room_id}, thread {thread_root_event_id:?} was closed \
                                or recreated; ending this subscriber task.");
                            return;
                        }

                        // We must send this update *after* the actual NewItems update,
                        // otherwise the RoomScreen UI won't be able to correctly locate the target event.
                        if let Some((index, found_event_id)) = found_target_event_id.take() {
                            target_event_id = None;
                            if timeline_update_sender.send(
                                TimelineUpdate::TargetEventFound {
                                    target_event_id: found_event_id.clone(),
                                    index,
                                }
                            ).is_err() {
                                log!("Timeline for room {room_id}, thread {thread_root_event_id:?} was closed \
                                    or recreated; ending this subscriber task.");
                                return;
                            }
                        }
                        SignalToUI::set_ui_signal();
                    }
                } else {
                    // Closed: our local items are updated above; remember to catch the UI up on reopen.
                    has_unsent_changes = true;
                    has_unsent_reset |= was_timeline_reset;
                }
            }
        }

        // This comes last because the UI only needs these items if it already knows that the timeline dropped them.
        Some(items) = async { dropped_items.as_mut()?.next().await }, if is_timeline_open => {
            if timeline_update_sender.send(TimelineUpdate::DroppedItems(items)).is_err() {
                return;
            }
            SignalToUI::set_ui_signal();
        }

        else => {
            break;
        }
    } }

    error!("Error: unexpectedly ended timeline subscriber for room {room_id}, thread {thread_root_event_id:?}.");
}

/// Shown in the browser tab once the homeserver redirects back to Robrix's local web server.
#[cfg(not(target_os = "ios"))]
const LOGIN_REDIRECT_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Robrix</title></head>\
<body style=\"font-family: sans-serif; text-align: center; padding-top: 3em\">\
<h2>Almost done!</h2><p>You can close this tab and return to Robrix.</p></body></html>";

/// Fetches the URL of the homeserver's web page where the user can perform the given `action`,
/// or that of its account management page if it has no page for that action.
async fn get_account_management_url(
    client: &Client,
    action: AccountManagementAction,
    action_data: AccountManagementActionData<'_>,
) -> AccountManagementUrl {
    // Only homeservers that use oauth have an account management page.
    match client.oauth().cached_server_metadata().await {
        Ok(md) => {
            let url = if md.is_account_management_action_supported(&action) {
                md.account_management_url_with_action(action_data)
            } else {
                md.account_management_uri
            };
            url.map_or(AccountManagementUrl::Unavailable, AccountManagementUrl::Known)
        }
        Err(e @ OAuthDiscoveryError::NotSupported) => {
            log!("The current homeserver has no account management page: {e}");
            AccountManagementUrl::Unavailable
        }
        Err(e) => {
            warning!("Couldn't discover the account management page: {e}");
            AccountManagementUrl::Unknown
        }
    }
}

/// Queries the homeserver for login methods and posts the result to the login screen.
///
/// This function builds a client but we keep it around so the upcoming login can reuse it.
async fn discover_login_methods(homeserver: String) {
    let result = async {
        let (client, client_session) = get_or_build_login_client(&homeserver).await.map_err(|e| {
            error!("Failed to connect to homeserver {homeserver:?}: {e:?}");
            stringify_client_build_error(&e)
        })?;
        let oauth_supports_create_account = match client.oauth().server_metadata().await {
            Ok(metadata) => Some(metadata.prompt_values_supported.contains(&Prompt::Create)),
            Err(e) => {
                if !e.is_not_supported() {
                    warning!("OAuth discovery failed for homeserver {homeserver:?}, trying legacy login: {e}");
                }
                None
            }
        };
        // OAuth-only logins generally mean that it doesn't support password login
        let flows = match client.matrix_auth().get_login_types().await {
            Ok(response) => response.flows,
            Err(_) if oauth_supports_create_account.is_some() => Vec::new(),
            Err(e) => {
                error!("Failed to query the login methods of homeserver {homeserver:?}: {e:?}");
                return Err(format!("Could not query the homeserver's login methods: {}", explain_matrix_error(&e.into())));
            }
        };
        let methods = LoginMethods {
            has_oauth: oauth_supports_create_account.is_some(),
            supports_create_account: oauth_supports_create_account.unwrap_or(false),
            has_password: flows.iter().any(|flow| matches!(flow, LoginType::Password(_))),
            // On OAuth homeservers, legacy SSO points to the exact same sign-in page,
            // so we don't need to show both options in the login screen if they're all the same.
            has_sso: oauth_supports_create_account.is_none()
                && flows.iter().any(|flow| matches!(flow, LoginType::Sso(_))),
        };
        PREBUILT_LOGIN_CLIENT.lock().await.replace(PrebuiltLoginClient {
            homeserver: homeserver.clone(),
            client,
            client_session,
        });
        Ok(methods)
    }.await;
    log!("Got login methods for homeserver {homeserver:?}: {result:?}");
    Cx::post_action(LoginAction::LoginMethods { homeserver, result });
}

/// Takes the prebuilt client if it was built for the given homeserver, otherwise builds a new one.
async fn get_or_build_login_client(
    homeserver: &str,
) -> Result<(Client, ClientSessionPersisted), ClientBuildError> {
    let prebuilt = PREBUILT_LOGIN_CLIENT.lock().await.take_if(|p| p.homeserver == homeserver);
    if let Some(PrebuiltLoginClient { client, client_session, .. }) = prebuilt {
        return Ok((client, client_session));
    }
    let cli = Cli {
        homeserver: homeserver.is_empty().not().then(|| homeserver.to_owned()),
        ..Default::default()
    };
    build_client(&cli, app_data_dir()).await
}

/// Runs a browser-based login attempt and sends the result to the login screen.
async fn browser_login_task(
    kind: BrowserLoginKind,
    homeserver: String,
    cancel: Arc<Notify>,
    mut redirects: UnboundedReceiver<String>,
    login_sender: Sender<LoginRequest>,
) {
    Cx::post_action(LoginAction::BrowserLoginStarted);
    Cx::post_action(LoginAction::Status {
        title: "Preparing to log in...".into(),
        status: "Connecting to the homeserver...".into(),
    });
    let login = async {
        let (client, client_session) = get_or_build_login_client(&homeserver).await?;
        warmup_homeserver_connection(&client).await.map_err(Error::from)?;
        let finished = match kind {
            // We don't really know for sure if this homeserver has OAuth, so fall back to SSO if it doesn't.
            BrowserLoginKind::OAuth { create_account } => match oauth_login(&client, create_account, &mut redirects).await {
                Err(Error::OAuth(e)) if matches!(*e, OAuthError::Discovery(OAuthDiscoveryError::NotSupported)) => {
                    legacy_sso_login(&client, &mut redirects).await
                }
                result => result,
            },
            BrowserLoginKind::LegacySso => legacy_sso_login(&client, &mut redirects).await,
        }?;
        Ok::<_, anyhow::Error>(finished.then_some((client, client_session)))
    };
    let result = tokio::select! {
        biased;
        // Handle login cancelation first
        _ = cancel.notified() => Ok(None),
        result = login => result,
    };
    match result {
        Ok(Some((client, client_session))) => {
            if let Err(e) = login_sender.send(LoginRequest::BrowserLoginSuccess(client, client_session)).await {
                error!("Error sending login request to login_sender: {e:?}");
                Cx::post_action(LoginAction::LoginFailure(String::from(
                    "BUG: failed to send login request to matrix worker thread."
                )));
            }
        }
        Ok(None) => {
            log!("Browser login was cancelled.");
            Cx::post_action(LoginAction::LoginCancelled);
        }
        Err(e) => {
            error!("Browser login failed: {e:?}");
            Cx::post_action(LoginAction::LoginFailure(stringify_login_error(&e)));
        }
    }
}

/// Returns an error message explaining why we couldn't connect to a homeserver to log in to it.
fn stringify_client_build_error(error: &ClientBuildError) -> String {
    let reason = match error {
        ClientBuildError::Http(HttpError::Reqwest(e)) if !e.is_timeout() => tokio::task::block_in_place(|| {
            // This includes a proxy that we can't reach, even if we connected directly because of that.
            let proxies = e.url().map_or(Ok(Vec::new()), |url| robius_proxy::proxies_for_url(url.as_str()));
            let proxy_errors = proxies.iter().flatten()
                .filter_map(|proxy| Some(proxy.connect_timeout(Duration::from_secs(1)).err()?.kind()));
            // iOS and macOS also return this error if the user doesn't let Robrix access their local network.
            let is_unreachable = std::iter::successors(std::error::Error::source(e), |e| e.source())
                .filter_map(|e| Some(e.downcast_ref::<io::Error>()?.kind()))
                .chain(proxy_errors)
                .any(|kind| kind == io::ErrorKind::HostUnreachable);
            match (proxies.as_deref(), is_unreachable) {
                (Ok([_, ..]), true) => "please check your system's proxy settings, and that Robrix is allowed to access your local network.",
                // It's an error if the settings refer to a script that can't be read.
                (Ok([_, ..]) | Err(robius_proxy::Error::Unavailable(_)), false) => "please check its address, your internet connection, and your system's proxy settings.",
                (_, true) => "please check its address, and that Robrix is allowed to access your local network.",
                (_, false) => "please check its address and your internet connection.",
            }
        }),
        ClientBuildError::Http(e) => stringify_http_error(e),
        // Something at that address answered us, but not like a homeserver does.
        ClientBuildError::AutoDiscovery(_) => "there's no Matrix homeserver at that address.",
        ClientBuildError::InvalidServerName | ClientBuildError::Url(_) => "that's not a valid homeserver address.",
        ClientBuildError::SlidingSyncVersion(_) => "it doesn't support sliding sync, which Robrix needs.",
        ClientBuildError::SqliteStore(_) => STORAGE_PROBLEM_TEXT,
        _ => UNKNOWN_ERROR_TEXT,
    };
    format!("Could not connect to the homeserver: {reason}")
}

/// Returns the text explaining why a login failed, which goes beneath a title that says it did.
fn stringify_login_error(error: &anyhow::Error) -> String {
    if let Some(error) = error.downcast_ref::<ClientBuildError>() {
        return stringify_client_build_error(error);
    }
    let reason = match error.downcast_ref::<Error>() {
        // These come from `browser_login_error()`, so their texts are meant for the user.
        Some(Error::Io(error)) if error.get_ref().is_some() => error.to_string().into(),
        Some(error) => explain_matrix_error(error),
        None => UNKNOWN_ERROR_TEXT.into(),
    };
    let mut chars = reason.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// Pings the homeserver before SSO opens a browser or sheet, retrying once.
/// Recovers from stale pooled connections so the first SSO click doesn't
/// fail visibly.
async fn warmup_homeserver_connection(client: &Client) -> matrix_sdk::HttpResult<()> {
    // `supported_versions()` doesn't cache for unauthenticated clients, so
    // it always hits the network, which is what we want for warmup.
    match client.supported_versions().await {
        Ok(_) => Ok(()),
        Err(e) => {
            warning!("Homeserver warmup failed (likely stale connection): {e:?}. Retrying once.");
            client.supported_versions().await.map(|_| ())
        }
    }
}

/// Logs what went wrong with a browser login, and returns an error with a text that tells the user about it.
///
/// See [`stringify_login_error()`], which shows that text.
fn browser_login_error(text: &'static str, details: impl std::fmt::Display) -> Error {
    error!("Browser login error: {details}");
    Error::Io(io::Error::other(text))
}

const BAD_LOGIN_REDIRECT_TEXT: &str = "the login page didn't send Robrix what it needs.";
#[cfg(target_os = "ios")]
const LOGIN_PAGE_FAILED_TEXT: &str = "the login page couldn't be opened.";

async fn oauth_login(
    client: &Client,
    create_account: bool,
    #[cfg_attr(target_os = "ios", allow(unused))]
    redirects: &mut UnboundedReceiver<String>,
) -> Result<bool, Error> {
    let parse = |url: &str| Url::parse(url).expect("hardcoded URL should parse");

    // Without a way back through our scheme's URLs, the browser redirects to a local web server.
    #[cfg(not(target_os = "ios"))]
    let (redirect_uri, local_server) = if can_redirect_to_robrix().await {
        (parse(LOGIN_REDIRECT_URI), None)
    } else {
        let (redirect_uri, redirect_handle) = LocalServerBuilder::new()
            .response(LocalServerResponse::Html(LOGIN_REDIRECT_PAGE.to_owned()))
            .spawn()
            .await?;
        (redirect_uri, Some(redirect_handle))
    };

    #[cfg(target_os = "ios")]
    let redirect_uri = parse(LOGIN_REDIRECT_URI);

    let metadata = ClientMetadata {
        client_name: Some(Localized::new("Robrix".to_owned(), None)),
        ..ClientMetadata::new(
            ApplicationType::Native,
            vec![OAuthGrantType::AuthorizationCode {
                // Loopback URIs are registered without a port, so any port works at login time.
                redirect_uris: vec![
                    parse("http://127.0.0.1/"),
                    parse("http://[::1]/"),
                    parse(LOGIN_REDIRECT_URI),
                ],
            }],
            Localized::new(parse("https://robius.rs/"), None),
        )
    };
    let registration_data = Raw::new(&metadata).expect("ClientMetadata should serialize").into();

    let oauth = client.oauth();
    let mut login = oauth.login(redirect_uri, None, Some(registration_data), None);
    if create_account {
        login = login.prompt(vec![Prompt::Create]);
    }
    #[cfg_attr(target_os = "ios", allow(unused_variables))]
    let OAuthAuthorizationData { url, state } = login.build().await?;

    #[cfg(not(target_os = "ios"))]
    let callback = {
        open_login_url(url.as_str())?;
        match local_server {
            Some(redirect_handle) => redirect_handle.await
                .ok_or_else(|| browser_login_error(BAD_LOGIN_REDIRECT_TEXT, "the redirect had no query string"))?
                .into(),
            None => wait_for_login_redirect(redirects, Some(state.secret())).await?.into(),
        }
    };

    #[cfg(target_os = "ios")]
    let callback = match run_ios_web_auth_session(url.as_str()).await? {
        Some(callback_url) => callback_url.into(),
        None => return Ok(false),
    };

    oauth.finish_login(callback).await?;
    // An OAuth login can't include the device's name, so the homeserver came up with one.
    tokio::spawn(set_device_name(client.clone(), "OAuth"));
    Ok(true)
}

async fn legacy_sso_login(
    client: &Client,
    #[cfg_attr(target_os = "ios", allow(unused))]
    redirects: &mut UnboundedReceiver<String>,
) -> Result<bool, Error> {
    let auth = client.matrix_auth();

    #[cfg(not(target_os = "ios"))] {
        if can_redirect_to_robrix().await {
            let sso_url = auth.get_sso_login_url(LOGIN_REDIRECT_URI, None).await?;
            open_login_url(&format!("{sso_url}&action=login"))?;
            let callback_url = wait_for_login_redirect(redirects, None).await?;
            auth.login_with_sso_callback(callback_url.into())
                .map_err(|e| browser_login_error(BAD_LOGIN_REDIRECT_TEXT, e))?
                .initial_device_display_name(&device_name("SSO"))
                .await?;
        } else {
            // Without a way back through our scheme's URLs, this redirects to a local web server.
            auth.login_sso(|sso_url: String| async move { open_login_url(&format!("{sso_url}&action=login")) })
                .initial_device_display_name(&device_name("SSO"))
                .await?;
        }
    }

    #[cfg(target_os = "ios")] {
        let sso_url = auth.get_sso_login_url(LOGIN_REDIRECT_URI, None).await?;
        let Some(callback_url) = run_ios_web_auth_session(&format!("{sso_url}&action=login")).await? else {
            return Ok(false);
        };
        auth.login_with_sso_callback(callback_url.into())
            .map_err(|e| browser_login_error(BAD_LOGIN_REDIRECT_TEXT, e))?
            .initial_device_display_name(&device_name("SSO"))
            .await?;
    }

    Ok(true)
}

/// Whether the OS opens the URLs of our login redirect's scheme in this very Robrix,
/// so the browser can pass a login back to us without a local web server.
///
/// It doesn't, e.g., for a macOS build that isn't running from its app bundle,
/// or a Windows or Linux build that isn't the installed one.
#[cfg(not(target_os = "ios"))]
async fn can_redirect_to_robrix() -> bool {
    let opens_robrix = tokio::task::spawn_blocking(|| robius_url_handler::opens_this_app(LOGIN_REDIRECT_SCHEME)).await;
    match opens_robrix {
        Ok(Ok(opens_robrix)) => opens_robrix,
        Ok(Err(e)) => {
            warning!("Couldn't tell whether login redirects open in Robrix, so we use a local web server instead: {e}");
            false
        }
        Err(e) => {
            error!("Couldn't tell whether login redirects open in Robrix: {e}");
            false
        }
    }
}

/// Waits for the browser to pass the login back to Robrix through our scheme's URL.
///
/// With a `state`, it skips the redirects of an earlier login attempt, whose browser tab may still finish.
#[cfg(not(target_os = "ios"))]
async fn wait_for_login_redirect(
    redirects: &mut UnboundedReceiver<String>,
    state: Option<&str>,
) -> Result<Url, Error> {
    loop {
        let Some(url) = redirects.recv().await else {
            return Err(Error::Io(io::Error::other("Robrix stopped waiting for the login to finish.")));
        };
        let url = match Url::parse(&url) {
            Ok(url) => url,
            Err(e) => {
                warning!("Ignoring a login redirect that isn't a valid URL: {e}");
                continue;
            }
        };
        if let Some(state) = state
            && !url.query_pairs().any(|(key, value)| key == "state" && value == state)
        {
            warning!("Ignoring a login redirect from an earlier login attempt.");
            continue;
        }
        return Ok(url);
    }
}

#[cfg(not(target_os = "ios"))]
fn open_login_url(url: &str) -> Result<(), Error> {
    Cx::post_action(LoginAction::Status {
        title: "Opening your browser...".into(),
        status: "Please finish logging in using your browser, and then come back to Robrix.".into(),
    });
    Uri::new(url).open().map_err(|e|
        browser_login_error("the login page couldn't be opened in your browser.", format!("{e:?}"))
    )
}

/// Opens `url` in an `ASWebAuthenticationSession` sheet, which keeps Robrix in the foreground,
/// and returns the callback URL it was redirected to.
///
/// Returns `Ok(None)` if the user cancelled/dismissed it.
#[cfg(target_os = "ios")]
async fn run_ios_web_auth_session(url: &str) -> Result<Option<Url>, Error> {
    use tokio::sync::oneshot;

    // Dismisses the login sheet if this future is dropped, e.g. when the user cancels.
    struct DismissOnDrop(robius_web_auth_session::AuthSessionHandle);
    impl Drop for DismissOnDrop {
        fn drop(&mut self) {
            self.0.cancel();
        }
    }

    Cx::post_action(LoginAction::Status {
        title: "Opening in-app authentication...".into(),
        status: "Please login using the authentication window that will appear.".into(),
    });
    let (tx, rx) = oneshot::channel::<robius_web_auth_session::Result<String>>();
    let tx = std::sync::Mutex::new(Some(tx));
    let handle = robius_web_auth_session::AuthSession::new(url, LOGIN_REDIRECT_SCHEME)
        .start(move |result| {
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(result);
            }
        })
        .map_err(|e| browser_login_error(LOGIN_PAGE_FAILED_TEXT, format!("failed to start ASWebAuthenticationSession: {e}")))?;
    let _dismiss_on_drop = DismissOnDrop(handle);

    let result = rx.await.map_err(|_|
        browser_login_error(LOGIN_PAGE_FAILED_TEXT, "ASWebAuthenticationSession completion handler dropped without firing")
    )?;
    match result {
        Ok(callback_url) => Url::parse(&callback_url).map(Some).map_err(|e|
            browser_login_error(BAD_LOGIN_REDIRECT_TEXT, format!("invalid login callback URL: {e}"))
        ),
        Err(robius_web_auth_session::Error::UserCancelled) => Ok(None),
        Err(e) => Err(browser_login_error(LOGIN_PAGE_FAILED_TEXT, format!("ASWebAuthenticationSession failed: {e}"))),
    }
}


bitflags! {
    /// The powers that a user has in a given room.
    #[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
    pub struct UserPowerLevels: u64 {
        const Ban = 1 << 0;
        const Invite = 1 << 1;
        const Kick = 1 << 2;
        const Redact = 1 << 3;
        const NotifyRoom = 1 << 4;
        // -------------------------------------
        // -- Copied from TimelineEventType ----
        // -- Unused powers are commented out --
        // -------------------------------------
        // const CallAnswer = 1 << 5;
        // const CallInvite = 1 << 6;
        // const CallHangup = 1 << 7;
        // const CallCandidates = 1 << 8;
        // const CallNegotiate = 1 << 9;
        // const CallReject = 1 << 10;
        // const CallSdpStreamMetadataChanged = 1 << 11;
        // const CallSelectAnswer = 1 << 12;
        // const KeyVerificationReady = 1 << 13;
        // const KeyVerificationStart = 1 << 14;
        // const KeyVerificationCancel = 1 << 15;
        // const KeyVerificationAccept = 1 << 16;
        // const KeyVerificationKey = 1 << 17;
        // const KeyVerificationMac = 1 << 18;
        // const KeyVerificationDone = 1 << 19;
        // const Location = 1 << 20;
        const Message = 1 << 21;
        // const PollStart = 1 << 22;
        const UnstablePollStart = 1 << 23;
        // const PollResponse = 1 << 24;
        const UnstablePollResponse = 1 << 25;
        // const PollEnd = 1 << 26;
        const UnstablePollEnd = 1 << 27;
        // const Beacon = 1 << 28;
        const Reaction = 1 << 29;
        // const RoomEncrypted = 1 << 30;
        const RoomMessage = 1 << 31;
        const RoomRedaction = 1 << 32;
        // const Sticker = 1 << 33;
        // const CallNotify = 1 << 34;
        // const PolicyRuleRoom = 1 << 35;
        // const PolicyRuleServer = 1 << 36;
        // const PolicyRuleUser = 1 << 37;
        // const RoomAliases = 1 << 38;
        // const RoomAvatar = 1 << 39;
        // const RoomCanonicalAlias = 1 << 40;
        // const RoomCreate = 1 << 41;
        // const RoomEncryption = 1 << 42;
        // const RoomGuestAccess = 1 << 43;
        // const RoomHistoryVisibility = 1 << 44;
        // const RoomJoinRules = 1 << 45;
        // const RoomMember = 1 << 46;
        // const RoomName = 1 << 47;
        const RoomPinnedEvents = 1 << 48;
        // const RoomPowerLevels = 1 << 49;
        // const RoomServerAcl = 1 << 50;
        // const RoomThirdPartyInvite = 1 << 51;
        // const RoomTombstone = 1 << 52;
        // const RoomTopic = 1 << 53;
        // const SpaceChild = 1 << 54;
        // const SpaceParent = 1 << 55;
        // const BeaconInfo = 1 << 56;
        // const CallMember = 1 << 57;
        // const MemberHints = 1 << 58;
        // -------------------------------------
        /// The user is a moderator, an admin, or one of the room's creators.
        const ModOrAdmin = 1 << 59;
    }
}
impl UserPowerLevels {
    pub fn from(power_levels: &RoomPowerLevels, user_id: &UserId) -> Self {
        let mut retval = UserPowerLevels::empty();
        let user_power = power_levels.for_user(user_id);
        retval.set(UserPowerLevels::Ban, user_power >= power_levels.ban);
        retval.set(UserPowerLevels::Invite, user_power >= power_levels.invite);
        retval.set(UserPowerLevels::Kick, user_power >= power_levels.kick);
        retval.set(UserPowerLevels::Redact, user_power >= power_levels.redact);
        retval.set(UserPowerLevels::NotifyRoom, user_power >= power_levels.notifications.room);
        retval.set(UserPowerLevels::Message, user_power >= power_levels.for_message(MessageLikeEventType::Message));
        retval.set(UserPowerLevels::Reaction, user_power >= power_levels.for_message(MessageLikeEventType::Reaction));
        retval.set(UserPowerLevels::RoomMessage, user_power >= power_levels.for_message(MessageLikeEventType::RoomMessage));
        retval.set(UserPowerLevels::RoomRedaction, user_power >= power_levels.for_message(MessageLikeEventType::RoomRedaction));
        retval.set(UserPowerLevels::UnstablePollStart, user_power >= power_levels.for_message(MessageLikeEventType::UnstablePollStart));
        retval.set(UserPowerLevels::UnstablePollResponse, user_power >= power_levels.for_message(MessageLikeEventType::UnstablePollResponse));
        retval.set(UserPowerLevels::UnstablePollEnd, user_power >= power_levels.for_message(MessageLikeEventType::UnstablePollEnd));
        retval.set(UserPowerLevels::RoomPinnedEvents, user_power >= power_levels.for_state(StateEventType::RoomPinnedEvents));
        retval.set(UserPowerLevels::ModOrAdmin, RoomMemberRole::suggested_role_for_power_level(user_power) != RoomMemberRole::User);
        retval
    }

    /// Returns the powers to assume that a user has until their real power levels arrive.
    ///
    /// This avoids unexpectedly hiding any regular UI elements, but inviting
    /// and moderation actions must only be offered to users who really can perform them.
    pub fn assumed_until_fetched() -> Self {
        Self::all() - (Self::Ban | Self::Invite | Self::Kick | Self::Redact | Self::ModOrAdmin)
    }

    pub async fn from_room(room: &Room, user_id: &UserId) -> Option<Self> {
        let room_power_levels = room.power_levels().await.ok()?;
        Some(UserPowerLevels::from(&room_power_levels, user_id))
    }

    pub fn can_ban(self) -> bool {
        self.contains(UserPowerLevels::Ban)
    }

    pub fn can_unban(self) -> bool {
        self.can_ban() && self.can_kick()
    }

    pub fn can_invite(self) -> bool {
        self.contains(UserPowerLevels::Invite)
    }

    pub fn can_kick(self) -> bool {
        self.contains(UserPowerLevels::Kick)
    }

    pub fn can_notify_room(self) -> bool {
        self.contains(UserPowerLevels::NotifyRoom)
    }

    pub fn can_redact_own(self) -> bool {
        self.contains(UserPowerLevels::RoomRedaction)
    }

    pub fn can_redact_others(self) -> bool {
        self.can_redact_own() && self.contains(UserPowerLevels::Redact)
    }

    pub fn can_send_message(self) -> bool {
        self.contains(UserPowerLevels::RoomMessage)
        || self.contains(UserPowerLevels::Message)
    }

    pub fn can_send_reaction(self) -> bool {
        self.contains(UserPowerLevels::Reaction)
    }

    /// Returns whether the user can start a poll.
    pub fn can_send_poll(self) -> bool {
        self.contains(UserPowerLevels::UnstablePollStart)
    }

    /// Returns whether the user can vote in a poll.
    pub fn can_vote_in_poll(self) -> bool {
        self.contains(UserPowerLevels::UnstablePollResponse)
    }

    /// Returns whether the user can end a poll, as long as they started it or can delete others' messages.
    pub fn can_end_poll(self) -> bool {
        self.contains(UserPowerLevels::UnstablePollEnd)
    }

    #[doc(alias("unpin"))]
    pub fn can_pin(self) -> bool {
        self.contains(UserPowerLevels::RoomPinnedEvents)
    }

    pub fn is_mod_or_admin(self) -> bool {
        self.contains(UserPowerLevels::ModOrAdmin)
    }
}

/// The current user's power levels in the given room or space,
/// posted whenever they change or a [`MatrixRequest::GetRoomPowerLevels`] request fetches them.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub struct UserPowerLevelsUpdated {
    pub room_id: OwnedRoomId,
    pub user_power_levels: UserPowerLevels,
}


/// Drops session state and signals the login loop to wait for re-login.
/// Keeps `REQUEST_SENDER` alive, and also the `matrix_worker_task
/// which needs to keep running to receive the next login request.
pub async fn clear_app_state(config: &LogoutConfig) -> Result<()> {
    CLIENT.lock().unwrap().take();
    SYNC_SERVICE.lock().unwrap().take();
    SYNC_SERVICE_ASSUMED_RUNNING.store(false, Ordering::Release);
    set_blocked_users(HashSet::default());
    ALL_JOINED_ROOMS.lock().unwrap().clear();
    OWN_DISPLAY_NAME.lock().unwrap().take();
    LOGOUT_NOTIFY.notify_one();

    let on_clear_appstate = Arc::new(Notify::new());
    Cx::post_action(LogoutAction::ClearAppState { on_clear_appstate: on_clear_appstate.clone() });

    match tokio::time::timeout(config.app_state_cleanup_timeout, on_clear_appstate.notified()).await {
        Ok(_) => {
            log!("Received signal that UI-side app state was cleaned successfully");
            Ok(())
        }
        Err(_) => Err(anyhow!("Timed out waiting for UI-side app state cleanup")),
    }
}
