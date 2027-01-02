//! The top-level application content.
//!
//! See `init_process()` and `handle_startup()` for the first code that runs on app startup.

use std::{
    cell::RefCell,
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    time::Duration,
};
use makepad_widgets::*;
use matrix_sdk::{encryption::recovery::RecoveryState, ruma::{MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, events::media_preview_config::MediaPreviewConfigEventContent}};
use matrix_sdk_ui::sync_service::State as SyncServiceState;
use robius_theme::Theme;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use crate::{
    block_user_modal::{BlockUserModalAction, BlockUserModalWidgetRefExt},
    moderation_modal::{ModerationModalAction, ModerationModalWidgetRefExt},
    remove_messages_modal::{RemoveMessagesModalAction, RemoveMessagesModalWidgetRefExt},
    avatar_cache::{self, clear_avatar_cache, process_avatar_updates}, background_time::BackgroundTime, room_preview_cache::{self, clear_room_preview_cache, process_room_preview_updates}, home::{
        create_room_modal::{CreateRoomModalAction, CreateRoomModalWidgetRefExt}, poll_editor_modal::{PollEditorModalAction, PollEditorModalWidgetRefExt}, event_source_modal::{EventSourceModalAction, EventSourceModalWidgetRefExt}, edit_history_modal::{EditHistoryModalAction, EditHistoryModalWidgetRefExt}, home_screen::{MainViewVariantChangedAction, ScreenRestoredAction, effective_is_desktop}, invite_modal::{InviteModalAction, InviteModalWidgetRefExt}, leave_space_modal::{LeaveSpaceModalAction, LeaveSpaceModalWidgetRefExt}, main_desktop_ui::MainDesktopUiAction, nav_history::{GoForwardAction, NavHistory, can_navigate_history}, nav_history_menu::{ShowNavHistoryMenuAction, show_nav_history_menu}, read_receipts_popup::{ShowReadReceiptsAction, show_read_receipts_popup}, navigation_tab_bar::{NavigationBarAction, SelectedTab}, new_message_context_menu::NewMessageContextMenuWidgetRefExt, room_context_menu::RoomContextMenuWidgetRefExt, room_screen::{DropDecodedImagesAction, InviteAction, MessageAction, clear_timeline_states, invalidate_single_timeline_state, drop_docked_pane_data}, rooms_list::{RoomsListAction, RoomsListRef, clear_all_invited_rooms}, rooms_list_header::{RoomsListHeaderAction, SyncStatusGlobal, get_last_synced_at}, space_lobby::clear_space_lobby_states, space_switcher::{ShowSpaceSwitcherAction, show_space_switcher}, title_bar_buttons::enable_title_bar_buttons
    }, join_leave_room_modal::{
        JoinLeaveRoomModalAction, JoinLeaveRoomModalWidgetRefExt
    }, login::login_screen::LoginAction, logout::{delete_account_modal::{DeleteAccountModalAction, DeleteAccountModalWidgetRefExt}, logout_confirm_modal::{LogoutAction, LogoutConfirmModalAction, LogoutConfirmModalWidgetRefExt}}, persistence::{self, WindowGeomTracker}, profile::{user_devices::{UserDevicesAction, clear_user_devices_cache, handle_user_devices_action}, user_profile_cache::{self, clear_user_profile_cache, process_user_profile_updates}, user_verification_cache::{clear_user_verification_cache, process_user_verification_updates}}, room::{BasicRoomDetails, membership::{clear_room_membership_cache, process_room_membership_updates}, room_pane::{self, PaneLayout, RoomPaneKind}}, settings::{app_preferences::{AppPreferences, AppPreferencesAction, AppearanceGlobal, UiZoom}, encryption_settings::{EncryptionModalAction, EncryptionModalWidgetRefExt}, media_preview_config::{MediaPreviewConfigAction, handle_media_preview_config_action, save_unsaved_changes}, system_theme::{self, SystemThemeAction}, text_rendering::apply_simpler_text_rendering}, shared::{attachment_download::{DownloadsFolderAction, handle_downloads_folder_action}, confirmation_modal::{ConfirmationModalContent, ConfirmationModalWidgetRefExt}, context_menu::{ContextMenuClosed, close_context_menus, get_keyboard_height, is_context_menu_shown, menu_position_margin}, downloaded_files::{AttachmentSavedAction, DownloadedFiles, FileAccessRestoredAction}, image_viewer::{ImageViewerAction, LoadState}, inline_image::{self, clear_inline_image_cache}, popup_list::{PopupKind, enqueue_popup_notification}, recent_emojis::{RecentEmojis, RecentEmojisAction, clear_recent_emojis, handle_recent_emojis_action, restore_recent_emojis, save_recent_emojis}, speech_text_input::cancel_all_dictation}, sliding_sync::{DirectMessageRoomAction, MatrixRequest, RecoveryAction, TimelineKind, current_user_id, get_client, submit_async_request}, utils::{self, ConfirmOpenUrlAction, RoomNameId, explain_matrix_error}, verification::{UserVerificationRequestAction, VerificationAction}, verification_modal::{
        VerificationModalAction,
        VerificationModalWidgetRefExt,
        show_dm_room_creation_confirmation,
    }
};
use crate::shared::file_upload_modal::{FileUploadModalWidgetRefExt, FileUploadModalAction};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    load_all_resources() do #(App::script_component(vm)) {
        ui: Root {
            main_window := Window {
                window.inner_size: vec2(1280, 800)
                window.title: "Robrix"
                pass.clear_color: (COLOR_WINDOW_CLEAR)
                caption_bar +: {
                    draw_bg.color: (COLOR_CAPTION_BAR_BG)
                    caption_label +: {
                        // Overlaying the nav history buttons keeps them from pushing the title off-center.
                        flow: Overlay
                        label +: {
                            draw_text +: { color: (COLOR_TEXT_TITLE) }
                            text: "Robrix"
                        }
                        View {
                            width: Fill, height: Fit
                            title_bar_buttons := TitleBarButtons { is_in_caption_bar: true }
                        }
                    }
                    // The min/max/close buttons only show up on Windows and on Linux without native decorations.
                    windows_buttons +: {
                        min +: {
                            draw_bg +: {
                                color: (COLOR_CAPTION_BUTTON_ICON)
                                color_hover: (COLOR_CAPTION_BUTTON_ICON_HOVER)
                                color_down: (COLOR_CAPTION_BUTTON_ICON_HOVER)
                                bg_color_hover: (COLOR_CAPTION_BUTTON_BG_HOVER)
                                bg_color_down: (COLOR_CAPTION_BUTTON_BG_DOWN)
                            }
                        }
                        max +: {
                            draw_bg +: {
                                color: (COLOR_CAPTION_BUTTON_ICON)
                                color_hover: (COLOR_CAPTION_BUTTON_ICON_HOVER)
                                color_down: (COLOR_CAPTION_BUTTON_ICON_HOVER)
                                bg_color_hover: (COLOR_CAPTION_BUTTON_BG_HOVER)
                                bg_color_down: (COLOR_CAPTION_BUTTON_BG_DOWN)
                            }
                        }
                        close +: {
                            draw_bg +: { color: (COLOR_CAPTION_BUTTON_ICON) }
                        }
                    }
                }

                body +: {
                    // All safe area insets are handled by widgets that might draw in those areas,
                    // like the NavigationTabBar or room screen content.
                    padding: 0
                    keyboard_min_shift: 12.0

                    overlay_container := View {
                        width: Fill, height: Fill,
                        flow: Overlay,

                        home_screen_view := View {
                            visible: false
                            home_screen := HomeScreen {}
                        }
                        join_leave_modal := Modal {
                            content := JoinLeaveRoomModal {}
                        }
                        login_screen_view := View {
                            visible: true
                            margin: Inset{top: (mod.widgets.SAFE_INSET_PAD_TOP)}
                            login_screen := LoginScreen {}
                        }

                        image_viewer_modal := Modal {
                            content := ImageViewer {}
                        }
                        
                        // The popup that lets the user select users to mention, rooms to link,
                        // or a slash command to run (via kbd triggers like '@', '#', '/').
                        mention_popup := MentionablePopup { }

                        // Context menus should be shown in front of other UI elements,
                        // but behind verification modals.
                        new_message_context_menu := NewMessageContextMenu { }
                        room_context_menu := RoomContextMenu { }
                        nav_history_menu := NavHistoryMenu { }
                        space_switcher := SpaceSwitcher { }
                        emoji_picker_popup := EmojiPickerPopup { }
                        read_receipts_popup := ReadReceiptsPopup { }

                        // A modal to confirm sending out an invite to a room.
                        invite_confirmation_modal := Modal {
                            content := PositiveConfirmationModal {
                                buttons_view +: { accept_button +: {
                                    draw_icon +: { svg: (ICON_INVITE) }
                                    icon_walk: Walk{width: 28, height: Fit, margin: Inset{left: -10, right: 2} }
                                } }
                            }
                        }

                        // A modal to invite a user to a room.
                        invite_modal := Modal {
                            content := InviteModal {}
                        }

                        // A modal to leave a space and choose which of its rooms to also leave.
                        leave_space_modal := Modal {
                            content := LeaveSpaceModal {}
                        }

                        // A modal to create a new room.
                        create_room_modal := Modal {
                            content := CreateRoomModal {}
                        }

                        // A modal to create a new poll or edit an existing one.
                        poll_editor_modal := Modal {
                            content := PollEditorModal {}
                        }

                        // Show the logout confirmation modal.
                        logout_confirm_modal := Modal {
                            content := LogoutConfirmModal {}
                        }

                        // A modal to delete the user's account.
                        delete_account_modal := Modal {
                            can_dismiss: false,
                            content := DeleteAccountModal {}
                        }

                        // Show the event source modal (View Source for messages).
                        event_source_modal := Modal {
                            content := EventSourceModal {}
                        }

                        // Show a message's edit history, from clicking its "edited" indicator.
                        edit_history_modal := Modal {
                            content := EditHistoryModal {}
                        }

                        // Show incoming verification requests in front of the aforementioned UI elements.
                        verification_modal := Modal {
                            can_dismiss: false,
                            content := VerificationModal {}
                        }
                        tsp_verification_modal := Modal {
                            content := TspVerificationModal {}
                        }

                        // Modal to deal with recovery key and encryption identity mgmt.
                        encryption_modal := Modal {
                            can_dismiss: false,
                            content := EncryptionModal {}
                        }

                        // A generic modal to confirm any positive action.
                        positive_confirmation_modal := Modal {
                            content := PositiveConfirmationModal {}
                        }

                        // A modal to confirm any deletion/removal action.
                        delete_confirmation_modal := Modal {
                            content := NegativeConfirmationModal {}
                        }

                        // A modal to confirm blocking or unblocking a user.
                        block_user_modal := Modal {
                            content := BlockUserModal {}
                        }

                        // A modal to confirm a moderation action, with an optional reason for it.
                        moderation_modal := Modal {
                            content := ModerationModal {}
                        }

                        // A modal to choose which of a user's messages to remove, and to show that happening.
                        remove_messages_modal := Modal {
                            content := RemoveMessagesModal {}
                        }

                        // A modal to preview and confirm file uploads.
                        file_upload_modal := Modal {
                            // The preview shrinks to keep the buttons above the soft keyboard.
                            keyboard_resize: true
                            content := FileUploadModal {}
                        }

                        PopupList {}

                        // Tooltips must be shown in front of all other UI elements,
                        // since they can be shown as a hover atop any other widget.
                        // This tooltip widget handles TooltipActions directly by itself,
                        // so we don't need to call show/hide ourselves.
                        app_tooltip := CalloutTooltip {
                            text_color: (COLOR_TOOLTIP_TEXT)
                            bg_color: (COLOR_TOOLTIP_BG)
                        }
                    }
                } // end of body
            }
        }
    }
}

// This runs before App::script_mod, so even the first frame uses the saved appearance.
app_main!(App, configure: |cx| {
    cx.set_global(AppearanceGlobal(persistence::load_appearance()));
    system_theme::init(cx);
    apply_simpler_text_rendering(cx, persistence::load_simpler_text_rendering());
});

#[derive(Script)]
pub struct App {
    #[live] ui: WidgetRef,
    /// The top-level app state, shared across various parts of the app.
    #[rust] app_state: AppState,
    #[rust] lifecycle: AppLifecycle,
    /// Latest known window geometry (size, fullscreen/maximized, etc).
    #[rust] window_geom: WindowGeomTracker,
}

impl ScriptHook for App {
    /// After a hot-reload update, refresh the login/home screen visibility.
    fn on_after_reload(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| {
            self.update_login_visibility(cx);
        });
    }

    /// After initial creation, set the global singletons for app-level shared widgets. (the PopupList and the mention autocomplete popup).
    fn on_after_new(&mut self, vm: &mut ScriptVm) {
        vm.with_cx_mut(|cx| {
            crate::shared::popup_list::set_global_popup_list(cx, &self.ui);
            crate::shared::mention_popup::set_global_mention_popup(cx, &self.ui);
            crate::shared::emoji_picker_popup::set_global_emoji_picker_popup(cx, &self.ui);
        });
    }
}

impl MatchEvent for App {
    fn handle_startup(&mut self, cx: &mut Cx) {
        self.lifecycle.has_ui = true;
        let main_window = self.ui.window(cx, ids!(main_window));
        if let Err(e) = self.window_geom.restore(cx, main_window) {
            error!("Failed to load window state: {}", e);
        }

        #[cfg(target_os = "macos")]
        self.install_macos_menu(cx);

        self.update_login_visibility(cx);

        crate::notifications::init(cx);
        crate::system_tray::init(cx);
        crate::system_tray::hide_window_on_login(cx, &self.ui);
        crate::deep_links::init();
        log!("App::Startup: starting matrix sdk loop");
        let _tokio_rt_handle = crate::sliding_sync::start_matrix_tokio().unwrap();
        // No event says that the app starts out active.
        crate::push::on_app_active_changed(cx.is_app_active());

        #[cfg(feature = "tsp")] {
            log!("App::Startup: initializing TSP (Trust Spanning Protocol) module.");
            crate::tsp::tsp_init(_tokio_rt_handle).unwrap();
        }

        crate::temp_storage::schedule_temp_dir_cleanup();
    }

    fn handle_signal(&mut self, cx: &mut Cx) {
        // Apply background updates to these caches before any widget sees this Signal.
        process_user_profile_updates(cx);
        process_user_verification_updates(cx);
        process_avatar_updates(cx);
        process_room_preview_updates(cx);
        process_room_membership_updates(cx);
    }

    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let invite_confirmation_modal_content = self.ui.confirmation_modal(cx, ids!(invite_confirmation_modal.content));
        if let Some(_accepted) = invite_confirmation_modal_content.closed(actions) {
            self.ui.modal(cx, ids!(invite_confirmation_modal)).close(cx);
        }

        let delete_confirmation_modal_content = self.ui.confirmation_modal(cx, ids!(delete_confirmation_modal.content));
        if let Some(_accepted) = delete_confirmation_modal_content.closed(actions) {
            self.ui.modal(cx, ids!(delete_confirmation_modal)).close(cx);
        }

        let positive_confirmation_modal_content = self.ui.confirmation_modal(cx, ids!(positive_confirmation_modal.content));
        if let Some(_accepted) = positive_confirmation_modal_content.closed(actions) {
            self.ui.modal(cx, ids!(positive_confirmation_modal)).close(cx);
        }

        for action in actions {
            if let Some(SystemThemeAction(theme)) = action.downcast_ref() {
                system_theme::set_system_theme(cx, *theme);
                continue;
            }
            if crate::notifications::handle_action(cx, action, &self.app_state, &self.ui) {
                continue;
            }
            if crate::system_tray::handle_action(cx, action, &self.ui) {
                continue;
            }
            if crate::deep_links::handle_action(cx, action, &self.app_state, &self.ui) {
                continue;
            }
            if crate::push::handle_action(cx, action) {
                continue;
            }

            match action.downcast_ref() {
                Some(LogoutConfirmModalAction::Open) => {
                    let logout_confirm_modal = self.ui.logout_confirm_modal(cx, ids!(logout_confirm_modal.content));
                    logout_confirm_modal.reset_state(cx);
                    if self.app_state.recovery_state == RecoveryState::Disabled {
                        logout_confirm_modal.set_message(cx, "Are you sure you want to logout?\n\n\
                            Your encryption keys aren't backed up. If this is your only device, you'll \
                            lose access to your encrypted messages for good.\n\n\
                            Set up key backup in Settings before you log out.");
                    }
                    self.ui.modal(cx, ids!(logout_confirm_modal)).open(cx);
                    continue;
                },
                Some(LogoutConfirmModalAction::Close { was_internal, .. }) => {
                    if *was_internal {
                        self.ui.modal(cx, ids!(logout_confirm_modal)).close(cx);
                    }
                    continue;
                },
                _ => {}
            }

            match action.downcast_ref() {
                Some(DeleteAccountModalAction::Open) => {
                    self.ui.delete_account_modal(cx, ids!(delete_account_modal.content)).start(cx);
                    self.ui.modal(cx, ids!(delete_account_modal)).open(cx);
                    continue;
                }
                Some(DeleteAccountModalAction::Close) => {
                    self.ui.modal(cx, ids!(delete_account_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            match action.downcast_ref() {
                Some(LogoutAction::LogoutSuccess) => {
                    cancel_all_dictation();
                    self.app_state.logged_in = false;
                    self.ui.modal(cx, ids!(logout_confirm_modal)).close(cx);
                    self.ui.modal(cx, ids!(delete_account_modal)).close(cx);
                    self.update_login_visibility(cx);
                    self.ui.redraw(cx);
                    continue;
                }
                Some(LogoutAction::ClearAppState { on_clear_appstate }) =>  {
                    // Clear and reset all app state to its default.
                    clear_all_app_state(cx);
                    self.ui.modal(cx, ids!(verification_modal)).close(cx);
                    self.ui.remove_messages_modal(cx, ids!(remove_messages_modal.content)).reset();
                    self.ui.modal(cx, ids!(remove_messages_modal)).close(cx);
                    self.app_state = Default::default();
                    // We also need to broadcast those default values out,
                    // such that all other widgets can be reset to their default state.
                    self.app_state.app_prefs.broadcast_all(cx);
                    on_clear_appstate.notify_one();
                    continue;
                }
                _ => {}
            }

            if let Some(DropDecodedImagesAction(image_keys)) = action.downcast_ref() {
                for image_key in image_keys {
                    evict_image_from_cache(cx, image_key);
                }
                continue;
            }

            if let Some(LoginAction::LoginSuccess) = action.downcast_ref() {
                log!("Received LoginAction::LoginSuccess, hiding login view.");
                // The previous session may have failed to fetch some of these, e.g., because its token expired.
                avatar_cache::clear_all_pending_and_failed_requests();
                inline_image::clear_all_pending_and_failed_requests();
                self.app_state.logged_in = true;
                self.update_login_visibility(cx);
                self.ui.redraw(cx);
                continue;
            }

            // If a login failure occurs mid-session (e.g., an expired/revoked token detected
            // by `handle_session_changes`), navigate back to the login screen.
            // When not yet logged in, the login_screen widget handles displaying the failure modal.
            if let Some(LoginAction::LoginFailure(_)) = action.downcast_ref() {
                if self.app_state.logged_in {
                    log!("Received LoginAction::LoginFailure while logged in; showing login screen.");
                    cancel_all_dictation();
                    // The next session only reports membership changes that happen after it starts,
                    // so our cached memberships could go stale (or belong to a different account).
                    clear_room_membership_cache(cx);
                    self.app_state.logged_in = false;
                    self.app_state.recovery_state = RecoveryState::Unknown;
                    self.update_login_visibility(cx);
                    self.ui.redraw(cx);
                }
                // Do NOT continue here — let the action propagate to the LoginScreen widget,
                // which will open the login_status_modal to show the failure message.
            }

            // Robrix only runs without its window while the user is logged in.
            if let Some(LoginAction::LoginRequired) = action.downcast_ref() {
                crate::system_tray::reopen_window(cx, &self.ui);
                continue;
            }

            // Sync indicators like the RoomsListHeader may not exist yet,
            // so we keep the latest sync status for them to show once they're created.
            if let Some(RoomsListHeaderAction::SetSyncStatus(status)) = action.downcast_ref() {
                cx.global::<SyncStatusGlobal>().room_list_sync_status = Some(status.clone());
                // When shaders get built in the background, we create the Settings page once we're synced,
                // so its shaders are ready before it's first opened.
                if status.is_fully_synced && cx.is_building_shaders_in_background() {
                    cx.action(NavigationBarAction::PrepareSettings);
                }
                continue;
            }
            if let Some(RoomsListHeaderAction::StateUpdate(state)) = action.downcast_ref() {
                let is_offline = matches!(state, SyncServiceState::Offline);
                let was_offline = std::mem::replace(&mut cx.global::<SyncStatusGlobal>().is_offline, is_offline);
                if was_offline && !is_offline {
                    // Clear stale `Requested`/`Failed` entries from global caches,
                    // as any requests submitted while offline have likely failed,
                    // leaving entries that permanently block re-fetching.
                    // Note: per-room caches (media, link preview) are cleared
                    // by RoomScreen in response to the StateUpdate action.
                    user_profile_cache::clear_all_pending_requests();
                    avatar_cache::clear_all_pending_and_failed_requests();
                    inline_image::clear_all_pending_and_failed_requests();
                    room_preview_cache::clear_all_pending_requests();
                    // Redraw everything so that widgets re-fetch any info they were still waiting on.
                    cx.redraw_all();
                    // Now that we're no longer offline, we also need to tell the
                    // ProfileIcon to refresh itself and fetch our own user's profile again.
                    SignalToUI::set_ui_signal();
                }
                continue;
            }

            // Handle actions for the file upload modal.
            if let Some(action) = action.downcast_ref::<FileUploadModalAction>() {
                let outer_modal = self.ui.modal(cx, ids!(file_upload_modal));
                self.ui.file_upload_modal(cx, ids!(file_upload_modal.content))
                    .handle_file_previewer_action(cx, outer_modal, action);
                continue;
            }

            // Handle an action requesting to open the new message context menu.
            if let MessageAction::OpenMessageContextMenu { details, abs_pos, own_reactions } = action.as_widget_action().cast() {
                self.ui.callout_tooltip(cx, ids!(app_tooltip)).hide(cx);
                // Use the overlay container's rect (not the window's) to correctly position
                // the context menu relative to the body area, which excludes the caption bar.
                let rect = self.ui.view(cx, ids!(overlay_container)).area().rect(cx);
                self.ui.new_message_context_menu(cx, ids!(new_message_context_menu))
                    .show(cx, details, &own_reactions, abs_pos, rect);
                self.ui.redraw(cx);
                continue;
            }

            // Handle an action requesting to open the room context menu.
            if let RoomsListAction::OpenRoomContextMenu { details, pos } = action.as_widget_action().cast() {
                self.ui.callout_tooltip(cx, ids!(app_tooltip)).hide(cx);
                let room_context_menu = self.ui.room_context_menu(cx, ids!(room_context_menu));
                let expected_dimensions = room_context_menu.show(cx, details);
                // Use the overlay container's rect (not the window's) to correctly position
                // the context menu relative to the body area, which excludes the caption bar.
                let rect = self.ui.view(cx, ids!(overlay_container)).area().rect(cx);
                let margin = menu_position_margin(cx, rect, pos, expected_dimensions);
                if let Some(mut main_content) = room_context_menu.view(cx, ids!(main_content)).borrow_mut() {
                    main_content.walk.margin = margin;
                }
                self.ui.redraw(cx);
                continue;
            }

            if action.downcast_ref::<ContextMenuClosed>().is_some() {
                continue;
            }

            if let Some(recent_emojis_action) = action.downcast_ref::<RecentEmojisAction>() {
                handle_recent_emojis_action(cx, recent_emojis_action);
                continue;
            }

            // Widgets showing a user's devices also handle this action, after we've handled it here.
            if let Some(user_devices_action) = action.downcast_ref::<UserDevicesAction>() {
                handle_user_devices_action(cx, user_devices_action);
                continue;
            }

            if let Some(config_action) = action.downcast_ref::<MediaPreviewConfigAction>() {
                handle_media_preview_config_action(cx, &mut self.app_state, config_action);
                continue;
            }

            if let Some(saved) = action.downcast_ref::<AttachmentSavedAction>() {
                self.app_state.downloaded_files.remember(saved);
                continue;
            }

            if let Some(restored) = action.downcast_ref::<FileAccessRestoredAction>() {
                self.app_state.downloaded_files.on_access_restored(cx, restored);
                continue;
            }

            // The media settings also handle this action, after we've handled it here.
            if let Some(folder_action) = action.downcast_ref::<DownloadsFolderAction>() {
                handle_downloads_folder_action(cx, &mut self.app_state.app_prefs, folder_action);
                continue;
            }

            if let Some(action) = action.downcast_ref::<ShowNavHistoryMenuAction>() {
                show_nav_history_menu(cx, &self.ui, &self.app_state, action);
                continue;
            }

            if let Some(action) = action.downcast_ref::<ShowSpaceSwitcherAction>() {
                show_space_switcher(cx, &self.ui, action);
                continue;
            }

            if let Some(action) = action.downcast_ref::<ShowReadReceiptsAction>() {
                show_read_receipts_popup(cx, &self.ui, action);
                continue;
            }

            // If a room screen or another screen was just restored, it may have taken over
            // the cancel gesture scope, so renew that scope for any modal that's still open.
            if action.downcast_ref::<ScreenRestoredAction>().is_some() {
                self.ui.view(cx, ids!(overlay_container)).children(&mut |_id, child| {
                    child.as_modal().renew_cancel_scope(cx);
                });
                continue;
            }

            // If the view mode switched, hide any context menu since they're now atop something else.
            if action.downcast_ref::<MainViewVariantChangedAction>().is_some() {
                close_context_menus(cx, &self.ui);
                continue;
            }

            // Handle room name changes by updating all cached instances.
            if let Some(
                AppStateAction::RoomNameUpdated(new_room_name)
                | AppStateAction::RoomLoadedSuccessfully { room_name_id: new_room_name, .. }
            ) = action.downcast_ref() {
                if let Some(selected_room) = self.app_state.selected_room.as_mut() {
                    selected_room.update_room_name(new_room_name);
                }
                for room in self.app_state.nav_history.screens_mut() {
                    room.update_room_name(new_room_name);
                }
                self.app_state.selected_tab.update_space_name(new_room_name);
                for saved in std::iter::once(&mut self.app_state.saved_dock_state_home)
                    .chain(self.app_state.saved_dock_state_per_space.values_mut())
                {
                    for room in saved.selected_room.iter_mut().chain(saved.room_order.iter_mut()) {
                        room.update_room_name(new_room_name);
                    }
                    // The tab's name is what actually gets rendered when a saved dock
                    // is loaded, so it has to be updated alongside the `SelectedRoom`.
                    for (tab_id, room) in saved.open_rooms.iter_mut() {
                        if room.update_room_name(new_room_name)
                            && let Some(DockItem::Tab { name, .. }) = saved.dock_items.get_mut(tab_id)
                        {
                            *name = room.display_name();
                        }
                    }
                }
            }

            // Handle actions that instruct us to update the top-level app state.
            match action.downcast_ref() {
                Some(AppStateAction::RoomFocused(selected_room)) => {
                    self.app_state.set_selected_room(cx, Some(selected_room.clone()));
                    continue;
                }
                Some(AppStateAction::FocusNone) => {
                    self.app_state.set_selected_room(cx, None);
                    continue;
                }
                Some(AppStateAction::UpgradedInviteToJoinedRoom { room_id, is_space }) => {
                    if let Some(selected_room) = self.app_state.selected_room.as_mut()
                        && selected_room.upgrade_invite_to_joined(room_id, *is_space)
                    {
                        self.ui.redraw(cx);
                    }
                    for room in self.app_state.nav_history.screens_mut().chain(self.app_state.visible_dock_rooms.iter_mut()) {
                        room.upgrade_invite_to_joined(room_id, *is_space);
                    }
                    // Make sure that saved docks (for other spaces) get updated too.
                    for saved in std::iter::once(&mut self.app_state.saved_dock_state_home)
                        .chain(self.app_state.saved_dock_state_per_space.values_mut())
                    {
                        for room in saved.selected_room.iter_mut().chain(saved.room_order.iter_mut()) {
                            room.upgrade_invite_to_joined(room_id, *is_space);
                        }
                        // The tab's kind is what decides which screen gets shown when a saved room is loaded,
                        // so we have to change that in addition to the selected room itself.
                        for (tab_id, room) in saved.open_rooms.iter_mut() {
                            if room.upgrade_invite_to_joined(room_id, *is_space)
                                && let Some(DockItem::Tab { kind, name, .. }) = saved.dock_items.get_mut(tab_id)
                            {
                                *kind = room.dock_kind();
                                *name = room.display_name();
                            }
                        }
                    }
                    // A shown invite screen is now the joined room's screen.
                    crate::notifications::on_visible_screens_changed(cx, &self.app_state);
                    continue;
                }
                Some(AppStateAction::RestoreAppStateFromPersistentState(app_state)) => {
                    let old_app_state = std::mem::replace(&mut self.app_state, (**app_state).clone());
                    // Ignore the `logged_in` state that was stored persistently.
                    self.app_state.logged_in = old_app_state.logged_in;
                    // The recovery state isn't persisted, so keep what we already know.
                    self.app_state.recovery_state = old_app_state.recovery_state;
                    // Nor are these, so we keep whatever the user already opened.
                    self.app_state.selected_room = old_app_state.selected_room;
                    self.app_state.visible_dock_rooms = old_app_state.visible_dock_rooms;
                    self.app_state.nav_history = old_app_state.nav_history;
                    self.app_state.selected_tab = old_app_state.selected_tab;
                    // Keep any attachments that the user downloaded before the app state was restored.
                    self.app_state.downloaded_files.append(old_app_state.downloaded_files);
                    self.app_state.minimized_pinned_messages.extend(old_app_state.minimized_pinned_messages);
                    room_pane::restore_saved_layout(self.app_state.room_pane_layout);
                    if let Some(user_id) = current_user_id() {
                        restore_recent_emojis(cx, &user_id, self.app_state.recent_emojis.clone());
                    }
                    // Broadcast the restored preferences first so listeners
                    // (e.g. the Dock's captured `room_screen` template) are
                    // refreshed before `LoadDockFromAppState` instantiates
                    // any tabs from them.
                    self.app_state.app_prefs.broadcast_all(cx);
                    save_unsaved_changes(&self.app_state);
                    cx.action(MainDesktopUiAction::LoadDockFromAppState);
                    continue;
                }
                _ => {}
            }

            // Handle actions needed to open/close the block user modal.
            match action.downcast_ref() {
                Some(BlockUserModalAction::Open(request)) => {
                    self.ui.block_user_modal(cx, ids!(block_user_modal.content))
                        .set_info(cx, request.clone());
                    self.ui.modal(cx, ids!(block_user_modal)).open(cx);
                    continue;
                }
                Some(BlockUserModalAction::Close) => {
                    self.ui.modal(cx, ids!(block_user_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle actions needed to open/close the moderation modal.
            match action.downcast_ref() {
                Some(ModerationModalAction::Open(request)) => {
                    self.ui.moderation_modal(cx, ids!(moderation_modal.content))
                        .set_info(cx, request.clone());
                    self.ui.modal(cx, ids!(moderation_modal)).open(cx);
                    continue;
                }
                Some(ModerationModalAction::Close) => {
                    self.ui.modal(cx, ids!(moderation_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle actions needed to open/close and update the remove messages modal.
            match action.downcast_ref() {
                Some(RemoveMessagesModalAction::Open(request)) => {
                    self.ui.remove_messages_modal(cx, ids!(remove_messages_modal.content))
                        .show(cx, request.clone());
                    self.ui.modal(cx, ids!(remove_messages_modal)).open(cx);
                    continue;
                }
                Some(RemoveMessagesModalAction::Close) => {
                    self.ui.modal(cx, ids!(remove_messages_modal)).close(cx);
                    continue;
                }
                Some(RemoveMessagesModalAction::Update(update)) => {
                    self.ui.remove_messages_modal(cx, ids!(remove_messages_modal.content))
                        .handle_update(cx, update);
                    continue;
                }
                _ => {}
            }

            // Handle actions needed to open/close the join/leave room modal.
            match action.downcast_ref() {
                Some(JoinLeaveRoomModalAction::Open { kind, show_tip }) => {
                    self.ui
                        .join_leave_room_modal(cx, ids!(join_leave_modal.content))
                        .set_kind(cx, kind.clone(), *show_tip);
                    self.ui.modal(cx, ids!(join_leave_modal)).open(cx);
                    continue;
                }
                Some(JoinLeaveRoomModalAction::Close { was_internal, .. }) => {
                    if *was_internal {
                        self.ui.modal(cx, ids!(join_leave_modal)).close(cx);
                    }
                    continue;
                }
                _ => {}
            }

            // `VerificationAction`s come from a background thread, so they are NOT widget actions.
            // Therefore, we cannot use `as_widget_action().cast()` to match them.
            //
            // Note: other verification actions are handled by the verification modal itself.
            if let Some(VerificationAction::RequestReceived(state)) = action.downcast_ref() {
                self.ui.verification_modal(cx, ids!(verification_modal.content))
                    .initialize_with_data(cx, state.clone());
                self.ui.modal(cx, ids!(verification_modal)).open(cx);
                continue;
            }
            if let Some(VerificationModalAction::Close) = action.downcast_ref() {
                self.ui.modal(cx, ids!(verification_modal)).close(cx);
                continue;
            }
            if let Some(UserVerificationRequestAction::ConfirmDmRoomCreation { user_id, response_sender }) = action.downcast_ref() {
                show_dm_room_creation_confirmation(cx, user_id, response_sender);
                continue;
            }
            match action.downcast_ref() {
                Some(EncryptionModalAction::Show(mode)) => {
                    self.ui.encryption_modal(cx, ids!(encryption_modal.content)).show(cx, mode.clone());
                    self.ui.modal(cx, ids!(encryption_modal)).open(cx);
                    continue;
                }
                Some(EncryptionModalAction::Close) => {
                    self.ui.modal(cx, ids!(encryption_modal)).close(cx);
                    continue;
                }
                _ => {}
            }
            if let Some(RecoveryAction::StateChanged(state)) = action.downcast_ref() {
                self.app_state.recovery_state = *state;
                continue;
            }
            match action.downcast_ref() {
                Some(ImageViewerAction::Show(LoadState::Loading(_, _))) => {
                    self.ui.modal(cx, ids!(image_viewer_modal)).open(cx);
                    continue;
                }
                Some(ImageViewerAction::Hide) => {
                    self.ui.modal(cx, ids!(image_viewer_modal)).close(cx);
                    continue;
                }
                _ => {}
            }
            // Handle actions to open/close the TSP verification modal.
            #[cfg(feature = "tsp")] {
                use std::ops::Deref;
                use crate::tsp::{tsp_verification_modal::{TspVerificationModalAction, TspVerificationModalWidgetRefExt}, TspIdentityAction};

                if let Some(TspIdentityAction::ReceivedDidAssociationRequest { details, wallet_db }) = action.downcast_ref() {
                    self.ui.tsp_verification_modal(cx, ids!(tsp_verification_modal.content))
                        .initialize_with_details(cx, details.clone(), wallet_db.deref().clone());
                    self.ui.modal(cx, ids!(tsp_verification_modal)).open(cx);
                    continue;
                }
                if let Some(TspVerificationModalAction::Close) = action.downcast_ref() {
                    self.ui.modal(cx, ids!(tsp_verification_modal)).close(cx);
                    continue;
                }
            }

            // Handle a request to show the invite confirmation modal.
            if let Some(InviteAction::ShowInviteConfirmationModal(content_opt)) = action.downcast_ref() {
                if let Some(content) = content_opt.borrow_mut().take() {
                    invite_confirmation_modal_content.show(cx, content);
                    self.ui.modal(cx, ids!(invite_confirmation_modal)).open(cx);
                }
                continue;
            }

            // Handle a request to show the generic positive confirmation modal.
            if let Some(PositiveConfirmationModalAction::Show(content_opt)) = action.downcast_ref() {
                if let Some(content) = content_opt.borrow_mut().take() {
                    positive_confirmation_modal_content.show(cx, content);
                    self.ui.modal(cx, ids!(positive_confirmation_modal)).open(cx);
                }
                continue;
            }

            // Handle a request to confirm opening an unusual link, e.g., to a local file.
            if let Some(action) = action.downcast_ref::<ConfirmOpenUrlAction>() {
                positive_confirmation_modal_content.show(cx, action.modal_content());
                self.ui.modal(cx, ids!(positive_confirmation_modal)).open(cx);
                continue;
            }

            // Handle a request to show the delete confirmation modal.
            if let Some(ConfirmDeleteAction::Show(content_opt)) = action.downcast_ref() {
                if let Some(content) = content_opt.borrow_mut().take() {
                    self.ui.confirmation_modal(cx, ids!(delete_confirmation_modal.content)).show(cx, content);
                    self.ui.modal(cx, ids!(delete_confirmation_modal)).open(cx);
                }
                continue;
            }

            // Handle InviteModalAction to open/close the invite modal.
            match action.downcast_ref() {
                Some(InviteModalAction::Open(room_name_id)) => {
                    self.ui.invite_modal(cx, ids!(invite_modal.content)).show(cx, room_name_id.clone());
                    self.ui.modal(cx, ids!(invite_modal)).open(cx); 
                    continue;
                }
                Some(InviteModalAction::Close) => {
                    self.ui.modal(cx, ids!(invite_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle actions needed to open/close the leave space modal.
            match action.downcast_ref() {
                Some(LeaveSpaceModalAction::Open(space_name_id)) => {
                    self.ui.leave_space_modal(cx, ids!(leave_space_modal.content)).show(cx, space_name_id.clone());
                    self.ui.modal(cx, ids!(leave_space_modal)).open(cx);
                    continue;
                }
                Some(LeaveSpaceModalAction::Close) => {
                    self.ui.modal(cx, ids!(leave_space_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle actions needed to open/close the create room modal.
            match action.downcast_ref() {
                Some(CreateRoomModalAction::Open) => {
                    // Opening a modal gives key focus to its content, so we show the form afterwards to focus its name input.
                    self.ui.modal(cx, ids!(create_room_modal)).open(cx);
                    self.ui.create_room_modal(cx, ids!(create_room_modal.content)).show(cx);
                    continue;
                }
                Some(CreateRoomModalAction::Close) => {
                    self.ui.modal(cx, ids!(create_room_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle actions needed to open/close the poll editor modal.
            match action.downcast_ref() {
                Some(PollEditorModalAction::Create(timeline_kind)) => {
                    // Opening a modal gives key focus to its content, so we show the form afterwards to focus its question input.
                    self.ui.modal(cx, ids!(poll_editor_modal)).open(cx);
                    self.ui.poll_editor_modal(cx, ids!(poll_editor_modal.content)).show(cx, timeline_kind.clone(), None, None);
                    continue;
                }
                Some(PollEditorModalAction::Edit { timeline_kind, timeline_event_item_id, poll, rejected_edit }) => {
                    self.ui.modal(cx, ids!(poll_editor_modal)).open(cx);
                    self.ui.poll_editor_modal(cx, ids!(poll_editor_modal.content))
                        .show(cx, timeline_kind.clone(), Some((timeline_event_item_id.clone(), poll.clone())), rejected_edit.clone());
                    continue;
                }
                Some(PollEditorModalAction::EditResult { timeline_event_item_id, result }) => {
                    let poll_editor = self.ui.poll_editor_modal(cx, ids!(poll_editor_modal.content));
                    if self.ui.modal(cx, ids!(poll_editor_modal)).is_open() && poll_editor.is_saving(timeline_event_item_id) {
                        poll_editor.handle_edit_result(cx, result.clone());
                    } else if let Err(error) = result {
                        // The user closed the poll editor before hearing back, so tell them some other way.
                        enqueue_popup_notification(error.to_string(), PopupKind::Error, None);
                    }
                    continue;
                }
                Some(PollEditorModalAction::Close) => {
                    self.ui.modal(cx, ids!(poll_editor_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle EventSourceModalAction to open/close the event source modal.
            match action.downcast_ref() {
                Some(EventSourceModalAction::Open { room_id, event_id, latest_json }) => {
                    self.ui.event_source_modal(cx, ids!(event_source_modal.content))
                        .show(cx, room_id.clone(), event_id.clone(), latest_json.clone());
                    self.ui.modal(cx, ids!(event_source_modal)).open(cx);
                    continue;
                }
                Some(EventSourceModalAction::Close) => {
                    self.ui.modal(cx, ids!(event_source_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle EditHistoryModalAction to open/close the edit history modal.
            match action.downcast_ref() {
                Some(EditHistoryModalAction::Open(request)) => {
                    self.ui.edit_history_modal(cx, ids!(edit_history_modal.content)).show(cx, request.clone());
                    self.ui.modal(cx, ids!(edit_history_modal)).open(cx);
                    continue;
                }
                Some(EditHistoryModalAction::Close) => {
                    self.ui.modal(cx, ids!(edit_history_modal)).close(cx);
                    continue;
                }
                _ => {}
            }

            // Handle DirectMessageRoomActions
            match action.downcast_ref() {
                Some(
                    DirectMessageRoomAction::FoundExisting { room_name_id, .. }
                    | DirectMessageRoomAction::NewlyCreated { room_name_id, .. }
                ) => {
                    cx.action(AppStateAction::NavigateToRoom {
                        room_to_close: None,
                        destination_room: BasicRoomDetails::RoomId(room_name_id.clone()),
                        thread_root_event_id: None,
                    });
                }
                Some(DirectMessageRoomAction::DidNotExist { user_profile }) => {
                    let user_profile = user_profile.clone();
                    let body_text = match &user_profile.username {
                        Some(un) if !un.is_empty() => format!(
                            "You don't have an existing direct message room with {} ({}).\n\n\
                            Would you like to create one now?",
                            un,
                            user_profile.user_id,
                        ),
                        _ => format!(
                            "You don't have an existing direct message room with {}.\n\n\
                            Would you like to create one now?",
                            user_profile.user_id,
                        ),
                    };
                    positive_confirmation_modal_content.show(
                        cx,
                        ConfirmationModalContent {
                            title_text: "Create New Direct Message".into(),
                            body_text: body_text.into(),
                            accept_button_text: Some("Create DM".into()),
                            on_accept_clicked: Some(Box::new(move |_cx| {
                                submit_async_request(MatrixRequest::OpenOrCreateDirectMessage {
                                    user_profile,
                                    allow_create: true,
                                });
                                enqueue_popup_notification(
                                    "Sending request to create DM room...\n\nThe room will be shown once it has been created by the homeserver.".to_string(),
                                    PopupKind::Info,
                                    Some(10.0),
                                );
                            })),
                            ..Default::default()
                        },
                    );
                    self.ui.modal(cx, ids!(positive_confirmation_modal)).open(cx);
                }
                Some(DirectMessageRoomAction::FailedToCreate { user_profile, error }) => {
                    enqueue_popup_notification(
                        format!("Failed to create a new DM room with {}: {}", user_profile.displayable_name(), explain_matrix_error(error)),
                        PopupKind::Error,
                        None,
                    );
                }
                _ => {}
            }
        }
    }
}

/// Clears all thread-local UI caches (user profiles, invited rooms, and timeline states).
/// The `cx` parameter ensures that these thread-local caches are cleared on the main UI thread, 
fn clear_all_app_state(cx: &mut Cx) {
    room_pane::clear_all();
    clear_user_profile_cache(cx);
    clear_user_verification_cache(cx);
    clear_user_devices_cache(cx);
    clear_all_invited_rooms(cx);
    clear_timeline_states(cx);
    clear_space_lobby_states(cx);
    clear_avatar_cache(cx);
    clear_inline_image_cache(cx);
    clear_room_preview_cache(cx);
    clear_room_membership_cache(cx);
    clear_recent_emojis(cx);
}

#[derive(Debug)]
struct AppLifecycle {
    is_foreground: bool,
    is_active: bool,
    last_app_state_save: Option<AppStateSaveFingerprint>,
    shutdown_started: bool,
    /// Whether this process started its UI, which a background launch, e.g., for a push, may never do.
    has_ui: bool,
}

impl Default for AppLifecycle {
    fn default() -> Self {
        Self {
            is_foreground: true,
            is_active: true,
            last_app_state_save: None,
            shutdown_started: false,
            has_ui: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AppStateSaveFingerprint {
    user_id: OwnedUserId,
    hash: u64,
    len: usize,
}

impl AppStateSaveFingerprint {
    fn new(user_id: OwnedUserId, bytes: &[u8]) -> Self {
        let mut hasher = DefaultHasher::new();
        bytes.hash(&mut hasher);
        Self {
            user_id,
            hash: hasher.finish(),
            len: bytes.len(),
        }
    }
}

impl AppMain for App {
    fn init_process() {
        // only init logging/tracing once.
        //
        // We silence a few overly noisy SDK logs:
        // * `matrix_sdk::latest_events` emits a per-room info log whenever it skips computing a `LatestEventValue`.
        // * the timeline warns about "No avatar changes to update" on every user's display name change.
        // Note that this can still be overridden by setting RUST_LOG, e.g. `RUST_LOG=matrix_sdk::latest_events=info`
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(
                "info,matrix_sdk::latest_events=warn,matrix_sdk_ui::timeline::tasks=error",
            ));
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .try_init();

        // Before the notifications' single instance, which would take a later launch without the links it opens.
        crate::deep_links::init_process();
        crate::notifications::init_process();
        crate::autostart::init_process();

        // Initialize the project directory here from the main UI thread
        // such that background threads/tasks will be able to can access it.
        let _app_data_dir = crate::app_data_dir();
        log!("App::init_process(): app_data_dir: {:?}", _app_data_dir);

        // A push can start the Matrix core right away, which needs the app data dir above.
        crate::push::init_process();
    }

    fn script_mod(vm: &mut ScriptVm) -> makepad_widgets::ScriptValue {
        let theme = system_theme::effective_theme(vm.cx_mut());
        let native_appearance = system_theme::native_appearance(vm.cx_mut());
        vm.cx_mut().set_native_appearance(native_appearance);
        // Order matters: base widgets first, then app widgets, then app UI.
        makepad_widgets::theme_mod(vm);
        match theme {
            Theme::Light => script_eval!(vm, { mod.theme = mod.themes.light }),
            Theme::Dark => script_eval!(vm, { mod.theme = mod.themes.dark }),
        };
        makepad_widgets::widgets_mod(vm);
        makepad_code_editor::script_mod(vm);
        crate::shared::script_mod(vm, theme);
        // The settings categories' shared widgets, which the TSP Wallet's settings also use.
        crate::settings::settings_widgets::script_mod(vm);

        #[cfg(feature = "tsp")]
        crate::tsp::script_mod(vm);
        #[cfg(not(feature = "tsp"))]
        crate::tsp_dummy::script_mod(vm);

        // The settings show previews of the timeline, which need its speech bubbles.
        crate::home::speech_bubble::script_mod(vm);
        crate::settings::script_mod(vm);
        // RoomInputBar depends on these Home widgets; preload them before room::script_mod.
        crate::home::location_preview::script_mod(vm);
        crate::home::tombstone_footer::script_mod(vm);
        crate::home::editing_pane::script_mod(vm);
        crate::home::upload_progress::script_mod(vm);
        crate::home::identity_reset_banner::script_mod(vm);
        crate::home::failed_send_banner::script_mod(vm);
        crate::room::script_mod(vm);
        crate::join_leave_room_modal::script_mod(vm);
        crate::block_user_modal::script_mod(vm);
        crate::moderation_modal::script_mod(vm);
        crate::remove_messages_modal::script_mod(vm);
        crate::verification_modal::script_mod(vm);
        crate::profile::script_mod(vm);
        crate::home::script_mod(vm);
        crate::login::script_mod(vm);
        crate::logout::script_mod(vm);

        self::script_mod(vm)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        // The mentionable and emoji picker popups need special top-level handling to close them if needed.
        if matches!(event, Event::Draw(_) | Event::BackPressed { .. })
            || matches!(event, Event::KeyDown(key) if key.key_code == KeyCode::Escape)
        {
            use crate::shared::mention_popup::MentionablePopupRef;
            if cx.has_global::<MentionablePopupRef>() {
                cx.get_global::<MentionablePopupRef>().clone().close_if_input_inactive(cx);
            }
            crate::shared::emoji_picker_popup::get_emoji_picker_popup(cx).close_if_owner_inactive(cx);
        }

        if let Event::LiveEdit = event {
            self.app_state.app_prefs.broadcast_all(cx);
        }

        // Sync up our UI zoom override with the OS's DPI factor when it changes.
        if let Event::WindowGeomChange(e) = event {
            self.app_state.app_prefs.refresh_ui_zoom_override(cx);
            self.window_geom.observe(&e.new_geom);
        }

        // The soft keyboard moves everything under a shown tooltip, which would then point at the wrong spot.
        if get_keyboard_height(event).is_some() {
            self.ui.callout_tooltip(cx, ids!(app_tooltip)).hide(cx);
        }

        self.handle_ui_zoom_shortcuts(cx, event);
        if let Event::MacosMenuCommand(command) = event {
            self.handle_ui_zoom_menu_command(cx, *command);
        }

        // The mouse's forward button goes forward in the nav history.
        // But unlike the back button, nothing else claims/handles it, so we do so here.
        if let Event::MouseUp(e) = event
            && e.button.is_forward()
            && can_navigate_history(cx, &self.ui, &self.app_state)
            // There's nowhere to go forward to from the AddRoom screen.
            && !matches!(self.app_state.selected_tab, SelectedTab::AddRoom)
        {
            cx.action(GoForwardAction { steps: 1 });
        }

        // Forward events to the MatchEvent trait implementation.
        self.match_event(cx, event);
        // A widget that takes a touch's drag on a long press, like a text input selecting a word, responds to that long press.
        let unclaimed_long_press = match event {
            Event::LongPress(lp) if !cx.fingers.is_touch_drag_claimed(lp.uid) => Some(lp.uid),
            _ => None,
        };
        let scope = &mut Scope::with_data(&mut self.app_state);
        self.ui.handle_event(cx, event, scope);
        if unclaimed_long_press.is_some_and(|uid| cx.fingers.is_touch_drag_claimed(uid)) {
            utils::long_press_feedback(cx);
        }
        self.handle_lifecycle_event(cx, event);

        // Clicking the window caption bar should also close overlays like context menus.
        match event {
            Event::WindowDragQuery(dq) if is_context_menu_shown(cx, &self.ui) => {
                dq.response.set(WindowDragQueryResponse::Client);
            }
            Event::MouseDown(e) if self.ui.view(cx, ids!(caption_bar)).area().rect(cx).contains(e.abs) => {
                close_context_menus(cx, &self.ui);
            }
            _ => {}
        }

        // Now that the rest of the app has handled these actions, we can
        // enable/disable the nav buttons based on nav history state.
        if let Event::Actions(_) = event {
            enable_title_bar_buttons(cx, &self.ui, &self.app_state);
        }
    }
}

impl App {
    fn apply_ui_zoom(&mut self, cx: &mut Cx, new_zoom: UiZoom) {
        if new_zoom != self.app_state.app_prefs.ui_zoom {
            self.app_state.app_prefs.ui_zoom = new_zoom;
            self.app_state.app_prefs.on_ui_zoom_changed(cx);
        } else {
            // The zoom box in the settings may still hold a value that the user typed but didn't apply,
            // so this shows the current zoom there again.
            cx.action(AppPreferencesAction::UiZoomChanged(new_zoom));
        }
    }

    fn handle_ui_zoom_shortcuts(&mut self, cx: &mut Cx, event: &Event) {
        let Event::KeyDown(e) = event else { return };
        if !e.modifiers.is_primary() {
            return;
        }
        let current = self.app_state.app_prefs.ui_zoom;
        let new_zoom = match e.key_code {
            KeyCode::Equals | KeyCode::NumpadEquals | KeyCode::NumpadAdd => {
                current.zoom_in_by(UiZoom::STEP)
            }
            KeyCode::Minus | KeyCode::NumpadSubtract => current.zoom_out_by(UiZoom::STEP),
            KeyCode::Key0 | KeyCode::Numpad0 => UiZoom::reset(),
            _ => return,
        };
        self.apply_ui_zoom(cx, new_zoom);
    }

    /// Set up the menu bar entries, currently macOS-only.
    #[cfg(target_os = "macos")]
    fn install_macos_menu(&self, cx: &mut Cx) {
        cx.update_macos_menu(MacosMenu::Main {
            items: vec![
                MacosMenu::Sub {
                    name: "Robrix".into(),
                    items: vec![MacosMenu::Item {
                        name: "Quit Robrix".into(),
                        command: live_id!(quit),
                        key: KeyCode::KeyQ,
                        shift: false,
                        enabled: true,
                    }],
                },
                MacosMenu::Sub {
                    name: "View".into(),
                    items: vec![
                        MacosMenu::Item {
                            name: "Zoom In".into(),
                            command: live_id!(zoom_in),
                            key: KeyCode::Equals,
                            shift: true,
                            enabled: true,
                        },
                        MacosMenu::Item {
                            name: "Zoom Out".into(),
                            command: live_id!(zoom_out),
                            key: KeyCode::Minus,
                            shift: false,
                            enabled: true,
                        },
                        MacosMenu::Line,
                        MacosMenu::Item {
                            name: "Reset Zoom".into(),
                            command: live_id!(reset_zoom),
                            key: KeyCode::Key0,
                            shift: false,
                            enabled: true,
                        },
                    ],
                },
            ],
        });
    }

    /// Connects `MacosMenuCommand`s to the existing zoom shortcut handlers.
    fn handle_ui_zoom_menu_command(&mut self, cx: &mut Cx, command: LiveId) {
        let current = self.app_state.app_prefs.ui_zoom;
        let new_zoom = if command == live_id!(zoom_in) {
            current.zoom_in_by(UiZoom::STEP)
        } else if command == live_id!(zoom_out) {
            current.zoom_out_by(UiZoom::STEP)
        } else if command == live_id!(reset_zoom) {
            UiZoom::reset()
        } else {
            return;
        };
        self.apply_ui_zoom(cx, new_zoom);
    }

    fn handle_lifecycle_event(&mut self, cx: &mut Cx, event: &Event) {
        match event {
            Event::QuitRequested(e) => {
                log!("Received quit request: {:?}. Persisting state before allowing quit.", e.reason);
                self.persist_runtime_state(cx, "quit request");
            }
            Event::Pause => {
                if self.lifecycle.is_active {
                    log!("App paused; persisting runtime state.");
                    self.lifecycle.is_active = false;
                }
                self.persist_runtime_state(cx, "pause");
            }
            Event::Resume => {
                if !self.lifecycle.is_active {
                    log!("App resumed.");
                    self.lifecycle.is_active = true;
                }
                crate::sliding_sync::set_sync_service_desired_running(true, "app resume");
            }
            Event::Background => {
                cancel_all_dictation();
                if self.lifecycle.is_foreground {
                    log!("App entered background; persisting state and stopping Matrix sync.");
                    self.lifecycle.is_foreground = false;
                }
                // It ends below, once sync was told to stop.
                let _background_time = BackgroundTime::begin_for_databases();
                crate::notifications::on_background(cx);
                self.persist_runtime_state(cx, "background");
                crate::sliding_sync::set_sync_service_desired_running(false, "app background");
            }
            Event::WindowCloseRequested(e)
                if self.ui.window(cx, ids!(main_window)).window_id() == Some(e.window_id) => {
                    log!("Main window close requested; persisting runtime state.");
                    self.persist_runtime_state(cx, "main window close request");
                }
            Event::WindowClosed(e)
                if self.ui.window(cx, ids!(main_window)).window_id() == Some(e.window_id) => {
                    let keeps_running = crate::system_tray::keeps_running_when_closed(cx, &self.app_state);
                    cx.set_quit_on_last_window_closed(!keeps_running);
                    if keeps_running {
                        self.handle_closed_to_tray(cx);
                    }
                }
            Event::Foreground => {
                if !self.lifecycle.is_foreground {
                    log!("App entered foreground; starting Matrix sync.");
                    self.lifecycle.is_foreground = true;
                }
                crate::notifications::on_foreground(cx);
                crate::sliding_sync::set_sync_service_desired_running(true, "app foreground");
            }
            Event::AppActiveChanged(is_active) => {
                crate::notifications::on_app_active_changed(cx, *is_active);
                crate::push::on_app_active_changed(*is_active);
                if *is_active {
                    crate::sliding_sync::restart_stuck_sync();
                }
            }
            Event::Shutdown => {
                cancel_all_dictation();
                self.handle_shutdown(cx);
            }
            _ => {}
        }
    }

    /// Handles that the main window closed while Robrix keeps running in the system tray.
    fn handle_closed_to_tray(&mut self, cx: &mut Cx) {
        log!("Main window closed; Robrix keeps running in the system tray.");
        cancel_all_dictation();
        close_context_menus(cx, &self.ui);
        self.persist_runtime_state(cx, "main window close");
        // The next window opens where this one was.
        let main_window = self.ui.window(cx, ids!(main_window));
        if let Err(e) = self.window_geom.restore(cx, main_window) {
            error!("Failed to load window state: {}", e);
        }
        crate::system_tray::show_first_close_notice();
    }

    fn persist_runtime_state(&mut self, cx: &mut Cx, reason: &'static str) {
        let window_ref = self.ui.window(cx, ids!(main_window));
        if let Err(e) = self.window_geom.save(cx, window_ref) {
            error!("Failed to save window state during {reason}. Error: {e}");
        }
        crate::notifications::save_state(cx);

        let Some(user_id) = current_user_id() else {
            log!("Skipping app state persistence during {reason}: no logged-in Matrix user.");
            return;
        };

        self.app_state.room_pane_layout = room_pane::saved_layout();
        self.app_state.last_synced_at = get_last_synced_at(cx).or(self.app_state.last_synced_at);
        self.app_state.recent_emojis = save_recent_emojis(cx, &user_id);
        // The rooms list isn't created until it's first shown.
        if cx.has_global::<RoomsListRef>() {
            cx.get_global::<RoomsListRef>().clone().save_space_graph(cx, &user_id);
        }
        let app_state_json = match persistence::serialize_app_state(&self.app_state) {
            Ok(bytes) => bytes,
            Err(e) => {
                error!("Failed to serialize app state during {reason}. Error: {e}");
                return;
            }
        };
        let fingerprint = AppStateSaveFingerprint::new(user_id.clone(), &app_state_json);
        if self.lifecycle.last_app_state_save.as_ref() == Some(&fingerprint) {
            log!("Skipping app state persistence during {reason}: state is unchanged.");
            return;
        }

        if let Err(e) = persistence::save_app_state_bytes(&app_state_json, &user_id) {
            error!("Failed to save app state during {reason}. Error: {e}");
        } else {
            self.lifecycle.last_app_state_save = Some(fingerprint);
        }
    }

    fn handle_shutdown(&mut self, cx: &mut Cx) {
        if self.lifecycle.shutdown_started {
            // log!("Ignoring duplicate shutdown lifecycle event.");
            return;
        }
        self.lifecycle.shutdown_started = true;
        // iOS quits an app after it went to the background, and this still has to save something.
        let _background_time = BackgroundTime::begin_for_databases();
        crate::system_tray::on_shutdown(cx);
        crate::deep_links::on_shutdown();
        // A process without a UI, like one started for a push, takes a later launch's hand-off until this,
        // which would be lost while it shuts down, so that launch starts on its own instead.
        if !self.lifecycle.has_ui {
            robius_notifications::on_app_exit();
        }
        crate::notifications::on_shutdown(cx);
        // On some platforms, only this UI goes away.
        crate::push::on_app_active_changed(false);

        self.persist_runtime_state(cx, "shutdown");

        // We only wait briefly, so quitting stays quick: what sync can't save by then, the homeserver sends again.
        if let Err(_e) = crate::sliding_sync::stop_sync_service_for_shutdown(Duration::from_millis(100)) {
            log!("Shutting down while Matrix sync is still saving something.");
        }

        #[cfg(feature = "tsp")] {
            let tsp_state = std::mem::take(&mut *crate::tsp::tsp_state_ref().lock().unwrap());
            let res = crate::sliding_sync::block_on_async_with_timeout(
                Some(Duration::from_secs(3)),
                async move {
                    match tsp_state.close_and_serialize().await {
                        Ok(saved_state) => match persistence::save_tsp_state_async(saved_state).await {
                            Ok(_) => { }
                            Err(e) => error!("Failed to save TSP wallet state. Error: {e}"),
                        }
                        Err(e) => error!("Failed to close and serialize TSP wallet state. Error: {e}"),
                    }
                },
            );
            if let Err(_e) = res {
                error!("Failed to save TSP wallet state before app shutdown. Error: Timed Out.");
            }
        }

        if self.lifecycle.has_ui {
            robius_notifications::on_app_exit();
        }
    }

    fn update_login_visibility(&self, cx: &mut Cx) {
        let show_login = !self.app_state.logged_in;
        if show_login {
            // Context menus are in front of the login screen, e.g., when a session expires.
            close_context_menus(cx, &self.ui);
        } else {
            self.ui
                .modal(cx, ids!(login_screen_view.login_screen.login_status_modal))
                .close(cx);
        }
        self.ui.view(cx, ids!(login_screen_view)).set_visible(cx, show_login);
        self.ui.view(cx, ids!(home_screen_view)).set_visible(cx, !show_login);
    }


}

/// App-wide state that is stored persistently across multiple app runs
/// and shared/updated across various parts of the app.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct AppState {
    /// The currently-selected room, which is highlighted (selected) in the RoomsList
    /// and considered "active" in the main rooms screen.
    ///
    /// This isn't persisted because in mobile view mode, the rooms list shows no selection,
    /// and in desktop view mode, the selected room is obtained from the saved dock state
    #[serde(skip)]
    pub selected_room: Option<SelectedRoom>,
    /// The rooms and screens that the dock's panes are showing in desktop view mode, one per pane.
    #[serde(skip)]
    pub visible_dock_rooms: Vec<SelectedRoom>,
    /// The places that going back and forward return to, in both view modes.
    #[serde(skip)]
    pub nav_history: NavHistory,
    /// The currently-selected navigation tab: defines which top-level view is shown.
    ///
    /// This field is only updated by the `HomeScreen` widget, which has the
    /// necessary context to be able to determine how it should be modified.
    ///
    /// This is not saved to or restored from persistent storage,
    /// so the `Home` screen and tab are always selected upon app startup.
    #[serde(skip)]
    pub selected_tab: SelectedTab,
    /// The latest known recovery state.
    ///
    /// This isn't persisted, and is only updated by the top-level app.
    #[serde(skip)]
    pub recovery_state: RecoveryState,
    /// The saved "snapshot" of the dock's UI layout/state for the main "all rooms" home view.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub saved_dock_state_home: SavedDockState,
    /// The saved "snapshot" of the dock's UI layout/state for each space,
    /// keyed by the space ID.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub saved_dock_state_per_space: HashMap<OwnedRoomId, SavedDockState>,
    /// Whether a user is currently logged in to Robrix or not.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub logged_in: bool,
    /// App-wide user preferences/settings.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub app_prefs: AppPreferences,
    /// The layout that the user last chose for docked room panes.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub room_pane_layout: Option<PaneLayout>,
    /// Whether the user collapsed the rooms sidebar in desktop view mode, which applies to every space's dock.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub is_rooms_sidebar_collapsed: bool,
    /// When we last got a sync response, as of the last time this app state was saved.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub last_synced_at: Option<MilliSecondsSinceUnixEpoch>,
    /// The emoji that the user picked in Robrix, as of the last time this app state was saved.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub recent_emojis: RecentEmojis,
    /// What the user changed of their account's media preview config that isn't saved there yet.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub unsaved_media_preview_config: MediaPreviewConfigEventContent,
    /// Where the user's downloaded attachments were saved.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub downloaded_files: DownloadedFiles,
    /// The rooms whose pinned messages the user minimized, each with what was pinned there at that time.
    ///
    /// Once that changes, the room's pinned messages are shown again.
    #[serde(default, deserialize_with = "crate::utils::deserialize_or_default")]
    pub minimized_pinned_messages: HashMap<OwnedRoomId, Vec<OwnedEventId>>,
}

impl AppState {
    /// Sets the selected room or screen, and returns the previous one.
    pub fn set_selected_room(&mut self, cx: &mut Cx, selected_room: Option<SelectedRoom>) -> Option<SelectedRoom> {
        let old_selected_room = std::mem::replace(&mut self.selected_room, selected_room);
        self.on_visible_screens_changed(cx);
        old_selected_room
    }

    pub fn set_visible_dock_rooms(&mut self, cx: &mut Cx, visible_dock_rooms: Vec<SelectedRoom>) {
        self.visible_dock_rooms = visible_dock_rooms;
        self.on_visible_screens_changed(cx);
    }

    /// Returns the rooms and screens that the user can see right now.
    pub fn visible_screens(&self, cx: &mut Cx) -> &[SelectedRoom] {
        // Settings and AddRoom cover every room screen.
        if matches!(self.selected_tab, SelectedTab::Settings | SelectedTab::AddRoom) {
            &[]
        } else if effective_is_desktop(cx) {
            &self.visible_dock_rooms
        } else {
            self.selected_room.as_slice()
        }
    }

    fn on_visible_screens_changed(&self, cx: &mut Cx) {
        crate::notifications::on_visible_screens_changed(cx, self);
        // The messages that the user looks at get decrypted first.
        if let Some(client) = get_client() {
            let visible_rooms = self.selected_room.iter().chain(&self.visible_dock_rooms);
            client.encryption().prioritize_rooms(visible_rooms.map(|room| room.room_id().clone()).collect());
        }
    }
}

/// A snapshot of the main dock: all state needed to restore the dock tabs/layout.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct SavedDockState {
    /// All items contained in the dock, keyed by their room or space ID.
    pub dock_items: HashMap<LiveId, DockItem>,
    /// The rooms that are currently open, keyed by their room or space ID.
    pub open_rooms: FxHashMap<LiveId, SelectedRoom>,
    /// The order in which room/thread tabs were last viewed,
    /// from oldest at the front to most recent at the end.
    pub room_order: Vec<SelectedRoom>,
    /// The selected room tab in this dock when the dock state was saved.
    pub selected_room: Option<SelectedRoom>,
}

/// Represents a room currently or previously selected by the user.
///
/// ## PartialEq/Eq equality comparison behavior
/// * Room/Space names are ignored for the purpose of equality comparison.
/// * Two `SelectedRoom`s are considered equal if their `room_id`s are equal,
///   for `JoinedRoom`s, `InvitedRoom`s, and `Space`s.
/// * For `Thread`s, their `thread_root_event_id`s are also compared for equality.
/// * For `RoomPane`s, their pane `kind`s are also compared for equality.
/// * A `Thread` is never considered equal to a non-`Thread`, and the same for a `RoomPane`,
///   even if their `room_id`s are equal.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum SelectedRoom {
    JoinedRoom {
        room_name_id: RoomNameId,
    },
    Thread {
        room_name_id: RoomNameId,
        /// The event ID of the root message of this thread,
        /// which is used to distinguish this thread from the main room timeline.
        thread_root_event_id: OwnedEventId,
    },
    InvitedRoom {
        room_name_id: RoomNameId,
    },
    Space {
        #[serde(deserialize_with = "RoomNameId::deserialize_space")]
        space_name_id: RoomNameId,
    },
    /// An in-room pane (like its member list) that was popped out of the room screen
    /// and is now being shown in its own dock tab or mobile stack view.
    RoomPane {
        room_name_id: RoomNameId,
        kind: RoomPaneKind,
    },
}

impl SelectedRoom {
    pub fn room_id(&self) -> &OwnedRoomId {
        match self {
            SelectedRoom::JoinedRoom { room_name_id } => room_name_id.room_id(),
            SelectedRoom::InvitedRoom { room_name_id } => room_name_id.room_id(),
            SelectedRoom::Space { space_name_id } => space_name_id.room_id(),
            SelectedRoom::Thread { room_name_id, .. } => room_name_id.room_id(),
            SelectedRoom::RoomPane { room_name_id, .. } => room_name_id.room_id(),
        }
    }

    pub fn room_name(&self) -> &RoomNameId {
        match self {
            SelectedRoom::JoinedRoom { room_name_id } => room_name_id,
            SelectedRoom::InvitedRoom { room_name_id } => room_name_id,
            SelectedRoom::Space { space_name_id } => space_name_id,
            SelectedRoom::Thread { room_name_id, .. } => room_name_id,
            SelectedRoom::RoomPane { room_name_id, .. } => room_name_id,
        }
    }

    /// Returns the joined variant for the given space/room: `Space` if `is_space`, else `JoinedRoom`.
    pub fn to_joined(mut room_name_id: RoomNameId, is_space: bool) -> Self {
        room_name_id.set_is_space(is_space);
        match is_space {
            true  => SelectedRoom::Space { space_name_id: room_name_id },
            false => SelectedRoom::JoinedRoom { room_name_id },
        }
    }

    /// Upgrades this room from an invite to a joined room or space
    /// if its `room_id` matches the given `room_id`.
    ///
    /// Returns `true` if the room was an `InvitedRoom` with the same `room_id`
    /// that was successfully upgraded; otherwise, returns `false`.
    pub fn upgrade_invite_to_joined(&mut self, room_id: &RoomId, is_space: bool) -> bool {
        let SelectedRoom::InvitedRoom { room_name_id } = self else { return false };
        if room_name_id.room_id() != room_id { return false }
        *self = Self::to_joined(room_name_id.clone(), is_space);
        true
    }

    /// Updates this room's name if it refers to the same room (same room ID).
    ///
    /// Returns `true` if the name was replaced.
    pub fn update_room_name(&mut self, new_room_name: &RoomNameId) -> bool {
        let (SelectedRoom::JoinedRoom { room_name_id }
            | SelectedRoom::Thread { room_name_id, .. }
            | SelectedRoom::InvitedRoom { room_name_id }
            | SelectedRoom::Space { space_name_id: room_name_id }
            | SelectedRoom::RoomPane { room_name_id, .. }) = self;
        if room_name_id.room_id() != new_room_name.room_id()
            || room_name_id.display() == new_room_name.display()
        {
            return false;
        }
        *room_name_id = new_room_name.clone();
        true
    }

    /// Returns the timeline shown for this room or thread, or `None` if this is anything else.
    pub fn timeline_kind(&self) -> Option<TimelineKind> {
        let thread_root_event_id = match self {
            SelectedRoom::JoinedRoom { .. } => None,
            SelectedRoom::Thread { thread_root_event_id, .. } => Some(thread_root_event_id.clone()),
            _ => return None,
        };
        Some(TimelineKind::new(self.room_id().clone(), thread_root_event_id))
    }

    /// Returns the `LiveId` of the room tab corresponding to this `SelectedRoom`.
    pub fn tab_id(&self) -> LiveId {
        match self {
            SelectedRoom::Thread { room_name_id, thread_root_event_id } => {
                LiveId::from_str(
                    &format!("{}##{}", room_name_id.room_id(), thread_root_event_id)
                )
            }
            SelectedRoom::RoomPane { room_name_id, kind } => {
                LiveId::from_str(&format!("{}##pane:{}", room_name_id.room_id(), kind.as_str()))
            }
            other => LiveId::from_str(other.room_id().as_str()),
        }
    }

    /// Closes & cleans up the UI-side cached state and stops the backend async task
    /// for this thread timeline or room pane.
    ///
    /// If this is a main room timeline, it'll keep its UI state, but its docked panes will drop their data.
    ///
    /// This should be called only when the screen showing this room, thread, or pane
    /// has been fully hidden (e.g., its tab was closed, or the user navigated back on mobile view mode),
    /// but not when it's still reachable via the mobile nav stack or a saved desktop dock.
    pub fn drop_resources(&self, cx: &mut Cx) {
        match self {
            SelectedRoom::JoinedRoom { room_name_id } => {
                let timeline_kind = TimelineKind::MainRoom { room_id: room_name_id.room_id().clone() };
                drop_docked_pane_data(cx, &timeline_kind);
                room_pane::drop_pending(&timeline_kind);
            }
            SelectedRoom::Thread { room_name_id, thread_root_event_id } => {
                let room_id = room_name_id.room_id().clone();
                let timeline_kind = TimelineKind::Thread {
                    room_id: room_id.clone(),
                    thread_root_event_id: thread_root_event_id.clone(),
                };
                // Drop the stale UI cache so reopening rebuilds a fresh timeline instead of reusing
                // a cache whose backend is about to be freed.
                invalidate_single_timeline_state(cx, &timeline_kind);
                room_pane::drop_pending(&timeline_kind);
                submit_async_request(MatrixRequest::CloseThreadTimeline {
                    room_id,
                    thread_root_event_id: thread_root_event_id.clone(),
                });
            }
            SelectedRoom::RoomPane { room_name_id, kind } => {
                room_pane::drop_popped_out(room_name_id.room_id(), kind);
            }
            SelectedRoom::InvitedRoom { .. } | SelectedRoom::Space { .. } => {}
        }
    }

    /// Returns the display name to be shown for this room in the UI.
    pub fn display_name(&self) -> String {
        match self {
            SelectedRoom::JoinedRoom { room_name_id } => room_name_id.to_string(),
            SelectedRoom::InvitedRoom { room_name_id } => room_name_id.to_string(),
            SelectedRoom::Space { space_name_id } => format!("[Space] {space_name_id}"),
            SelectedRoom::Thread { room_name_id, .. } => format!("[Thread] {room_name_id}"),
            SelectedRoom::RoomPane { room_name_id, kind } => format!("[{}] {room_name_id}", kind.title()),
        }
    }

    /// Returns the dock-tab `kind` template id used to render this room.
    pub fn dock_kind(&self) -> LiveId {
        match self {
            SelectedRoom::JoinedRoom { .. } | SelectedRoom::Thread { .. } => id!(room_screen),
            SelectedRoom::InvitedRoom { .. } => id!(invite_screen),
            SelectedRoom::Space { .. } => id!(space_lobby_screen),
            SelectedRoom::RoomPane { .. } => id!(room_pane_screen),
        }
    }
}

impl PartialEq for SelectedRoom {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                SelectedRoom::Thread {
                    room_name_id: lhs_room_name_id,
                    thread_root_event_id: lhs_thread_root_event_id,
                },
                SelectedRoom::Thread {
                    room_name_id: rhs_room_name_id,
                    thread_root_event_id: rhs_thread_root_event_id,
                },
            ) => {
                lhs_room_name_id.room_id() == rhs_room_name_id.room_id()
                    && lhs_thread_root_event_id == rhs_thread_root_event_id
            }
            (SelectedRoom::Thread { .. }, _) | (_, SelectedRoom::Thread { .. }) => false,
            (
                SelectedRoom::RoomPane { room_name_id: lhs_room_name_id, kind: lhs_kind },
                SelectedRoom::RoomPane { room_name_id: rhs_room_name_id, kind: rhs_kind },
            ) => {
                lhs_room_name_id.room_id() == rhs_room_name_id.room_id() && lhs_kind == rhs_kind
            }
            (SelectedRoom::RoomPane { .. }, _) | (_, SelectedRoom::RoomPane { .. }) => false,
            _ => self.room_id() == other.room_id(),
        }
    }
}
impl Eq for SelectedRoom {}

/// Actions sent to the top-level App in order to update / restore its [`AppState`].
///
/// These are *NOT* widget actions.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum AppStateAction {
    /// The given room was focused (selected).
    RoomFocused(SelectedRoom),
    /// Resets the focus to none, meaning that no room is selected.
    FocusNone,
    /// The given room or space has successfully been upgraded from being displayed
    /// as an InviteScreen to a RoomScreen or SpaceLobbyScreen.
    UpgradedInviteToJoinedRoom {
        room_id: OwnedRoomId,
        is_space: bool,
    },
    /// The given room or space has a new name.
    ///
    /// This triggers an update to every cached copy of that room/space name.
    RoomNameUpdated(RoomNameId),
    /// The given app state was loaded from persistent storage
    /// and is ready to be restored.
    RestoreAppStateFromPersistentState(Box<AppState>),
    /// The given room was successfully loaded from the homeserver
    /// and is now known to our client.
    ///
    /// The RoomScreen for this room can now fully display the room's timeline.
    RoomLoadedSuccessfully {
        room_name_id: RoomNameId,
        /// `true` if this room is an invitation, `false` otherwise.
        is_invite: bool,
    },
    /// A request to navigate to a different room, optionally closing a prior/current room.
    NavigateToRoom {
        room_to_close: Option<OwnedRoomId>,
        destination_room: BasicRoomDetails,
        /// The root of the thread to show in that room, or `None` for its main timeline.
        thread_root_event_id: Option<OwnedEventId>,
    },
    /// A request to show the given joined space's lobby within the top-level space that it's in.
    NavigateToSpace {
        space_name_id: RoomNameId,
    },
}

/// An action to show the generic top-level positive confirmation modal.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub enum PositiveConfirmationModalAction {
    /// Show the confirmation modal with the given content.
    ///
    /// The content is wrapped in a `RefCell` to ensure that only one entity handles it
    /// and that that one entity can take ownership of the content object,
    /// which avoids having to clone it.
    Show(RefCell<Option<ConfirmationModalContent>>),
}

/// An action to show a deletion/removal confirmation modal.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub enum ConfirmDeleteAction {
    /// Show the deletion confirmation modal with the given content.
    ///
    /// The content is wrapped in a `RefCell` to ensure that only one entity handles it
    /// and that that one entity can take ownership of the content object,
    /// which avoids having to clone it.
    Show(RefCell<Option<ConfirmationModalContent>>),
}
