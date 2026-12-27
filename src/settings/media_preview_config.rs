//! Syncs the `auto_show_media` and `hide_invite_avatars` preferences with the user's other Matrix clients,
//! through the `m.media_preview_config` account data from [MSC4278].
//!
//! Other clients can also change `auto_show_media` for a single room, which we follow too; see [`RoomMediaRules`].
//!
//! [MSC4278]: https://github.com/matrix-org/matrix-spec-proposals/pull/4278

use eyeball::Subscriber;
use futures_util::{StreamExt, stream::{self, BoxStream}};
use makepad_widgets::{Cx, error};
use matrix_sdk::{
    Account, Client, Room,
    ruma::{
        OwnedUserId, UserId,
        events::{
            RoomAccountDataEvent,
            media_preview_config::{InviteAvatars, MediaPreviewConfigEventContent, MediaPreviews, UnstableMediaPreviewConfigEventContent},
            room::join_rules::{JoinRule, SyncRoomJoinRulesEvent},
        },
    },
};
use matrix_sdk_ui::room_list_service;
use tokio::{runtime::Handle, sync::{mpsc::UnboundedSender, watch}, task::JoinHandle};

use crate::{
    app::AppState,
    settings::app_preferences::{AppPreferencesGlobal, AutoShowMedia},
    shared::popup_list::{PopupKind, enqueue_popup_notification},
    sliding_sync::{MatrixRequest, current_user_id, get_client, submit_async_request, wait_to_retry_if_offline},
    utils,
};

impl From<MediaPreviews> for AutoShowMedia {
    fn from(media_previews: MediaPreviews) -> Self {
        match media_previews {
            MediaPreviews::On => Self::Always,
            MediaPreviews::Private => Self::InPrivateRooms,
            // The spec says to treat any value that we don't know as `Off`.
            _ => Self::Never,
        }
    }
}

impl From<AutoShowMedia> for MediaPreviews {
    fn from(auto_show_media: AutoShowMedia) -> Self {
        match auto_show_media {
            AutoShowMedia::Always => Self::On,
            AutoShowMedia::InPrivateRooms => Self::Private,
            AutoShowMedia::Never => Self::Off,
        }
    }
}

/// An action that the matrix worker posts about the given user's `m.media_preview_config`.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub enum MediaPreviewConfigAction {
    /// This is now the config in the user's account.
    Updated { user_id: OwnedUserId, config: MediaPreviewConfigEventContent },
    /// These changes were saved to the user's account.
    Saved { user_id: OwnedUserId, changes: MediaPreviewConfigEventContent },
    /// The user's latest changes couldn't be saved to their account.
    NotSaved { user_id: OwnedUserId, error: matrix_sdk::Error },
}

/// Applies the given action to the app state, and tells the user if their changes couldn't be saved.
pub fn handle_media_preview_config_action(cx: &mut Cx, app_state: &mut AppState, action: &MediaPreviewConfigAction) {
    let (MediaPreviewConfigAction::Updated { user_id, .. }
        | MediaPreviewConfigAction::Saved { user_id, .. }
        | MediaPreviewConfigAction::NotSaved { user_id, .. }) = action;
    if current_user_id().as_ref() != Some(user_id) {
        return;
    }
    let unsaved = &mut app_state.unsaved_media_preview_config;
    match action {
        MediaPreviewConfigAction::Updated { config, .. } => {
            let prefs = &mut app_state.app_prefs;
            // Anything that the user changed here and that isn't saved yet is newer than this config.
            let auto_show_media = config.media_previews.clone().unwrap_or_default().into();
            if unsaved.media_previews.is_none() && prefs.auto_show_media != auto_show_media {
                prefs.auto_show_media = auto_show_media;
                prefs.on_auto_show_media_changed(cx);
            }
            // Any value that we don't know hides them too, like with `auto_show_media`.
            let hide_invite_avatars = config.invite_avatars.clone().unwrap_or_default() != InviteAvatars::On;
            if unsaved.invite_avatars.is_none() && prefs.hide_invite_avatars != hide_invite_avatars {
                prefs.hide_invite_avatars = hide_invite_avatars;
                prefs.on_hide_invite_avatars_changed(cx);
            }
        }
        MediaPreviewConfigAction::Saved { changes, .. } => {
            // The user may have changed these again in the meantime.
            if unsaved.media_previews == changes.media_previews {
                unsaved.media_previews = None;
            }
            if unsaved.invite_avatars == changes.invite_avatars {
                unsaved.invite_avatars = None;
            }
        }
        MediaPreviewConfigAction::NotSaved { error, .. } => {
            enqueue_popup_notification(
                format!(
                    "Couldn't save this setting to your account, so it only applies to Robrix on this device.\n\nError: {}",
                    utils::stringify_matrix_error(error),
                ),
                PopupKind::Error,
                None,
            );
        }
    }
}

/// Changes the `auto_show_media` preference, both here and in the user's account.
pub fn set_auto_show_media(cx: &mut Cx, app_state: &mut AppState, auto_show_media: AutoShowMedia) {
    app_state.app_prefs.auto_show_media = auto_show_media;
    app_state.app_prefs.on_auto_show_media_changed(cx);
    app_state.unsaved_media_preview_config.media_previews = Some(auto_show_media.into());
    save_unsaved_changes(app_state);
}

/// Changes the `hide_invite_avatars` preference, both here and in the user's account.
pub fn set_hide_invite_avatars(cx: &mut Cx, app_state: &mut AppState, hide_invite_avatars: bool) {
    app_state.app_prefs.hide_invite_avatars = hide_invite_avatars;
    app_state.app_prefs.on_hide_invite_avatars_changed(cx);
    app_state.unsaved_media_preview_config.invite_avatars = Some(
        if hide_invite_avatars { InviteAvatars::Off } else { InviteAvatars::On }
    );
    save_unsaved_changes(app_state);
}

/// Saves any changes that aren't in the user's account yet, e.g., because Robrix was closed while offline.
pub fn save_unsaved_changes(app_state: &AppState) {
    let changes = &app_state.unsaved_media_preview_config;
    if changes.media_previews.is_some() || changes.invite_avatars.is_some() {
        submit_async_request(MatrixRequest::SaveMediaPreviewConfig { changes: changes.clone() });
    }
}

/// Posts the account's `m.media_preview_config` (if it has one) now and again every time it changes.
///
/// This waits for `app_state_load` first, since the preferences in the saved app state may be older.
///
/// Then this sets `is_loaded`, since we now know which images and avatars are hidden.
/// No rooms or spaces should be shown before that, as drawing them would fetch their hidden avatars.
///
/// This function spawns a task that captures a strong `Client` ref,
/// so the caller should abort+await it upon logout to ensure the Client gets dropped.
pub fn handle_media_preview_config_subscriber(
    client: Client,
    app_state_load: JoinHandle<()>,
    mut room_list_service_state: Subscriber<room_list_service::State>,
    is_loaded: watch::Sender<bool>,
) -> JoinHandle<()> {
    let is_new_login = client.rooms().is_empty();
    Handle::current().spawn(async move {
        let _ = app_state_load.await;
        let Some(user_id) = client.user_id().map(ToOwned::to_owned) else { return };
        let post_config = |config| Cx::post_action(MediaPreviewConfigAction::Updated { user_id: user_id.clone(), config });
        let account = client.account();
        if is_new_login {
            // The first sync response includes the config too, but the SDK only saves it after handling all of that
            // response's rooms. We request it separately so that those rooms don't have to wait.
            let first_sync_response = async {
                use room_list_service::State;
                // Any state besides these means that we got a sync response.
                let mut state = Some(room_list_service_state.get());
                while let Some(State::Init | State::Error { .. } | State::Terminated { .. }) = state {
                    state = room_list_service_state.next().await;
                }
            };
            tokio::select! {
                Ok(config) = account.fetch_media_preview_config_event_content() => {
                    if let Some(config) = config {
                        post_config(config);
                    }
                }
                () = first_sync_response => { }
            }
        }
        let (current_config, new_configs) = match account.observe_media_preview_config().await {
            Ok(observed) => observed,
            Err(e) => {
                error!("Failed to observe the account's media preview config: {e}");
                return;
            }
        };
        if let Some(config) = current_config {
            post_config(config);
        }
        is_loaded.send_replace(true);
        let mut new_configs = std::pin::pin!(new_configs);
        while let Some(config) = new_configs.next().await {
            post_config(config);
        }
    })
}

/// Spawns the task that saves the user's changes to their account, and returns the sender for
/// the user ID and all of that user's unsaved changes.
pub fn spawn_media_preview_config_writer() -> UnboundedSender<(OwnedUserId, MediaPreviewConfigEventContent)> {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<(OwnedUserId, _)>();
    Handle::current().spawn(async move {
        while let Some((mut user_id, mut changes)) = receiver.recv().await {
            loop {
                // The newest changes include all earlier ones that we haven't saved yet.
                while let Ok(newer) = receiver.try_recv() {
                    (user_id, changes) = newer;
                }
                // Skip changes that a previous account made before it logged out.
                let Some(client) = get_client().filter(|client| client.user_id() == Some(&user_id)) else { break };
                let result = save_changes(&client.account(), &changes).await;
                // We don't hold on to the client while we wait, so that the user can log out.
                drop(client);
                match result {
                    Ok(()) => Cx::post_action(MediaPreviewConfigAction::Saved { user_id, changes }),
                    Err(error) => {
                        if wait_to_retry_if_offline(&error).await {
                            continue;
                        }
                        error!("Failed to save the account's media preview config: {error}");
                        Cx::post_action(MediaPreviewConfigAction::NotSaved { user_id, error });
                    }
                }
                break;
            }
        }
    });
    sender
}

/// Saves the given changes to the account, without changing the rest of its config.
async fn save_changes(account: &Account, changes: &MediaPreviewConfigEventContent) -> matrix_sdk::Result<()> {
    let has_stable_config = account.fetch_account_data_static::<MediaPreviewConfigEventContent>().await?.is_some();
    let mut config = account.fetch_media_preview_config_event_content().await?.unwrap_or_default();
    config.media_previews = changes.media_previews.clone().or(config.media_previews);
    config.invite_avatars = changes.invite_avatars.clone().or(config.invite_avatars);
    // Element Web only uses the unstable config so far. The SDK (and thus Element X) only changes that one too,
    // but prefers the stable one if it exists, so creating that here would stop Element X from changing these settings.
    if has_stable_config {
        account.set_account_data(config.clone()).await?;
    }
    account.set_account_data(UnstableMediaPreviewConfigEventContent::from(config)).await?;
    Ok(())
}

/// What decides whether the images in a room are shown right away, along with the user's preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomMediaRules {
    /// What the user chose for only this room in another client, which overrides their preference.
    auto_show_media: Option<AutoShowMedia>,
    /// Whether this room is private, i.e., not just anyone can join it.
    is_private: bool,
}

impl RoomMediaRules {
    /// Returns whether the images in the given sender's messages in this room are shown right away.
    pub fn should_show_media_from(self, cx: &mut Cx, sender: &UserId) -> bool {
        // Our own images are never hidden, since we already know what's in them.
        self.should_show_others_media(cx) || current_user_id().is_some_and(|user_id| user_id == sender)
    }

    /// Returns whether the images that others sent in this room are shown right away.
    pub fn should_show_others_media(self, cx: &mut Cx) -> bool {
        self.should_show_others_media_with(cx.global::<AppPreferencesGlobal>().0.auto_show_media)
    }

    /// Like [`Self::should_show_others_media`], but with the given preference instead of the user's,
    /// for code that runs without a `Cx`.
    pub fn should_show_others_media_with(self, auto_show_media: AutoShowMedia) -> bool {
        match self.auto_show_media.unwrap_or(auto_show_media) {
            AutoShowMedia::Always => true,
            AutoShowMedia::InPrivateRooms => self.is_private,
            AutoShowMedia::Never => false,
        }
    }
}

/// Returns the given room's current media rules, and a stream of its media rules after each time they may have changed.
pub async fn observe_room_media_rules(room: &Room) -> (RoomMediaRules, BoxStream<'static, RoomMediaRules>) {
    let (client, room_id) = (room.client(), room.room_id());
    let config_observer = client.observe_room_events::<RoomAccountDataEvent<MediaPreviewConfigEventContent>, ()>(room_id);
    let unstable_config_observer = client.observe_room_events::<RoomAccountDataEvent<UnstableMediaPreviewConfigEventContent>, ()>(room_id);
    let join_rule_observer = client.observe_room_events::<SyncRoomJoinRulesEvent, ()>(room_id);
    let changes = stream::select(
        join_rule_observer.subscribe().map(drop),
        stream::select(config_observer.subscribe().map(drop), unstable_config_observer.subscribe().map(drop)),
    );
    let media_rules = get_room_media_rules(room).await;

    let room = room.clone();
    let new_media_rules = changes.then(move |()| {
        // The above streams end once their observers are dropped, so we keep those here.
        let _observers = (&config_observer, &unstable_config_observer, &join_rule_observer);
        let room = room.clone();
        async move { get_room_media_rules(&room).await }
    });
    (media_rules, new_media_rules.boxed())
}

/// Returns the given room's current media rules.
pub async fn get_room_media_rules(room: &Room) -> RoomMediaRules {
    let mut config = room.account_data_static::<MediaPreviewConfigEventContent>().await
        .ok()
        .flatten()
        .and_then(|raw| Some(raw.deserialize().ok()?.content));
    if config.is_none() {
        config = room.account_data_static::<UnstableMediaPreviewConfigEventContent>().await
            .ok()
            .flatten()
            .and_then(|raw| Some(raw.deserialize().ok()?.content.into()));
    }
    RoomMediaRules {
        auto_show_media: config.and_then(|config| config.media_previews).map(Into::into),
        // The spec says to treat any other join rule as public.
        is_private: matches!(
            room.join_rule(),
            Some(JoinRule::Invite | JoinRule::Knock | JoinRule::Restricted(_) | JoinRule::KnockRestricted(_))
        ),
    }
}
