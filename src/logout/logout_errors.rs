//! Improved error types for logout operations
use std::{borrow::Cow, fmt};

use super::delete_account_modal::AccountNotDeleted;
use crate::utils::{SERVER_SLOW_TEXT, UNKNOWN_ERROR_TEXT};

/// Categorized logout errors for better handling
#[derive(Debug, Clone, PartialEq)]
pub enum LogoutError {
    /// Recoverable errors - can retry or continue using app
    Recoverable(RecoverableError),
    /// Unrecoverable errors - app needs restart
    Unrecoverable(UnrecoverableError),
}

#[derive(Debug, Clone, PartialEq)]
pub enum RecoverableError {
    /// No access token present
    NoAccessToken,
    /// The server says that our access token is already invalid, so it has nothing left to log out
    TokenAlreadyInvalid,
    /// Server logout failed but can retry. Holds why, see [`explain_matrix_error()`](crate::utils::explain_matrix_error).
    ServerLogoutFailed(Cow<'static, str>),
    /// Timeout during operation
    Timeout(String),
    /// User cancelled the operation
    Cancelled,
    /// The homeserver didn't delete the user's account
    AccountNotDeleted(Box<AccountNotDeleted>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum UnrecoverableError {
    /// Key components (e.g., the client or sync service) have been cleared
    /// during a logout attempt, so Robrix cannot continue executing properly.
    ComponentsCleared,
    /// Failed after point of no return
    PostPointOfNoReturnFailure(String),
}

/// This is the latter half of an error message for the user, so use `Debug` to log an error.
impl fmt::Display for LogoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LogoutError::Recoverable(RecoverableError::NoAccessToken) => "You're not logged in.",
            LogoutError::Recoverable(RecoverableError::ServerLogoutFailed(reason)) => reason,
            LogoutError::Recoverable(RecoverableError::Timeout(_)) => SERVER_SLOW_TEXT,
            _ => UNKNOWN_ERROR_TEXT,
        })
    }
}

impl std::error::Error for LogoutError {}