
use makepad_widgets::*;

use crate::{app::AppState, home::navigation_tab_bar::{NavigationBarAction, get_own_profile}, profile::user_profile::UserProfile, settings::{PopulateMode, is_settings_screen_shown, account_settings::AccountSettingsWidgetExt, app_settings::AppSettingsWidgetExt, encryption_settings::EncryptionSettingsWidgetExt, notification_settings::NotificationSettingsWidgetExt, privacy_settings::PrivacySettingsWidgetExt, room_directory_settings::RoomDirectorySettingsWidgetExt}, shared::page_header::PAGE_SIDE_PADDING, utils};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // The main, top-level settings screen widget.
    mod.widgets.SettingsScreen = #(SettingsScreen::register_widget(vm)) {
        width: Fill, height: Fill,
        flow: Overlay

        View {
            flow: Down

            page_header := PageHeader {
                title_row +: { title +: { text: "All Settings" } }
            }

            scroll_view := ScrollYView {
                width: Fill, height: Fill
                flow: Down
                padding: Inset{left: #(PAGE_SIDE_PADDING), right: #(PAGE_SIDE_PADDING)}

                // The mobile root view makes this as tall as how far the header has slid up,
                // so the settings stay put while the header slides out of view.
                header_space := View { width: Fill, height: 0 }

                // The account settings section.
                account_settings := AccountSettings {}

                LineH { width: 425, padding: 10, margin: Inset{top: 20, bottom: 5} }

                // The Robrix app settings section.
                app_settings := AppSettings {}

                LineH { width: 425, padding: 10, margin: Inset{top: 20, bottom: 5} }

                // The notification settings section.
                notification_settings := NotificationSettings {}

                LineH { width: 425, padding: 10, margin: Inset{top: 20, bottom: 5} }

                // The recovery and encryption identity section.
                encryption_settings := EncryptionSettings {}

                // The section listing the other room directories that we search.
                room_directory_settings := RoomDirectorySettings {}

                // The privacy settings section.
                privacy_settings := PrivacySettings {}

                // The TSP wallet settings section.
                tsp_settings_screen := TspSettingsScreen {}

                // Add other settings sections here. (Don't forget to add a `show()` fn)

                // The About section, which should be the last item.
                about_settings := AboutSettings {}

                View {
                    width: Fill
                    height: 20
                }

                // The mobile root view makes this as tall as its bottom bars, so the settings can scroll out from under them.
                bottom_bars_space := View { width: Fill, height: 0 }
            }
        }

        // We want all modals to appear in front of the settings screen.
        create_wallet_modal := Modal {
            content := CreateWalletModal {}
        }

        create_did_modal := Modal {
            content := CreateDidModal {}
        }
    }
}


/// The top-level widget showing all app and user settings/preferences.
#[derive(Script, ScriptHook, Widget)]
pub struct SettingsScreen {
    #[deref] view: View,
    /// Held after this widget is populated.
    ///
    /// Note that it's never cleared because Makepad itself prevents any widget from
    /// consuming a cancel gesture while it's hidden (not visible).
    #[rust] cancel_scope: Option<CancelScope>,
    /// Whether to scroll to the notifications settings after our next draw.
    #[rust] is_revealing_notification_settings: bool,
}

impl Widget for SettingsScreen {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // The top-level PageFlip widget still sends events while settings is hidden,
        // so we have to ignore those non-interactive events.
        let is_shown = is_settings_screen_shown(scope);
        if !is_shown && (utils::is_interactive_hit_event(event) || matches!(event, Event::Signal)) {
            return;
        }
        self.view.handle_event(cx, event, scope);

        // ScriptReapply preserves text fields (String / ArcStringMut bail out),
        // but still resets `script_apply_eval`-driven bits (avatar, button colors).
        // Re-apply just those.
        // Never re-`set_text` user-editable inputs here, that would wipe in-progress edits.
        if matches!(event, Event::ScriptReapply | Event::LiveEdit) {
            if let Some(app_state) = scope.data.get::<AppState>() {
                self.populate_subwidgets(cx, PopulateMode::AfterReapply, None, app_state);
            }
        }

        // Close the pane if:
        // 1. The close button is clicked,
        // 2. The back navigational gesture/action occurs (e.g., Back on Android),
        // 3. The escape key is pressed while this pane owns the gesture,
        // 4. The back mouse button is clicked while this pane owns the gesture.
        let area = self.view.area();
        // Ownership decides for every gesture, not key focus. Checked before
        // `back_pressed()` because that call consumes: only the owner may make it.
        let close_pane = is_shown && {
            matches!(
                event,
                Event::Actions(actions) if self.button(cx, ids!(page_header.close_button)).clicked(actions)
            )
            || (self.cancel_scope.as_ref().is_some_and(|s| cx.owns_cancel(s))
                && (event.back_pressed()
                    || matches!(event, Event::KeyUp(key) if key.key_code == KeyCode::Escape)
                    // we must match on the raw event instead of hits, because the back button
                    // needs to work regardless of what widget captured its initial MouseDown event.
                    || matches!(event, Event::MouseUp(e) if e.button.is_back())
                )
            )
            || match event.hits(cx, area) {
                Hit::FingerDown(fde) if !fde.device.is_touch() => {
                    cx.set_key_focus(area);
                    false
                }
                _ => false,
            }
        };
        if close_pane {
            // Make sure nothing in the settings screen still has key focus when it's hidden.
            cx.set_key_focus(Area::Empty);
            cx.action(NavigationBarAction::CloseSettings);
        }

        if is_shown
            && let Event::Actions(actions) = event
            && actions.iter().any(|action| matches!(action.downcast_ref(), Some(SettingsScreenAction::RevealNotificationSettings)))
        {
            self.is_revealing_notification_settings = true;
            self.redraw(cx);
        }

        #[cfg(feature = "tsp")]
        if let Event::Actions(actions) = event {
            use crate::tsp::{
                create_did_modal::CreateDidModalAction,
                create_wallet_modal::CreateWalletModalAction,
            };

            for action in actions {
                // Handle the create wallet modal being opened or closed.
                match action.downcast_ref() {
                    Some(CreateWalletModalAction::Open) => {
                        use crate::tsp::create_wallet_modal::CreateWalletModalWidgetExt;
                        self.view.create_wallet_modal(cx, ids!(create_wallet_modal.content)).show(cx);
                        self.view.modal(cx, ids!(create_wallet_modal)).open(cx);
                    }
                    Some(CreateWalletModalAction::Close) => {
                        self.view.modal(cx, ids!(create_wallet_modal)).close(cx);
                    }
                    None => { }
                }

                // Handle the create DID modal being opened or closed.
                match action.downcast_ref() {
                    Some(CreateDidModalAction::Open) => {
                        use crate::tsp::create_did_modal::CreateDidModalWidgetExt;
                        self.view.create_did_modal(cx, ids!(create_did_modal.content)).show(cx);
                        self.view.modal(cx, ids!(create_did_modal)).open(cx);
                    }
                    Some(CreateDidModalAction::Close) => {
                        self.view.modal(cx, ids!(create_did_modal)).close(cx);
                    }
                    None => { }
                }
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)?;
        if std::mem::take(&mut self.is_revealing_notification_settings) {
            let scroll_view = self.view.view(cx, ids!(scroll_view));
            let section_rect = self.view.widget(cx, ids!(notification_settings)).area().rect(cx);
            // Drawn positions already have the current scroll subtracted, so we add it back.
            let scroll_y = scroll_view.scroll_extent().map_or(0.0, |extent| extent.pos.y);
            let section_y = section_rect.pos.y - scroll_view.area().rect(cx).pos.y + scroll_y;
            scroll_view.smooth_scroll_to(cx, dvec2(0.0, section_y));
        }
        DrawStep::done()
    }
}

impl SettingsScreen {
    /// Fetches the current user's profile and uses it to populate the settings screen.
    pub fn populate(&mut self, cx: &mut Cx, own_profile: Option<UserProfile>, app_state: &AppState) {
        if self.cancel_scope.is_none() {
            self.cancel_scope = Some(self.begin_cancel_scope(cx));
        }
        // If our own profile isn't available yet, the account settings fill it in once it arrives.
        let own_profile = own_profile.or_else(|| get_own_profile(cx));
        self.populate_subwidgets(cx, PopulateMode::Initial, own_profile, app_state);
        self.view.button(cx, ids!(page_header.close_button)).reset_hover(cx);
        cx.set_key_focus(self.view.area());
        self.redraw(cx);
    }

    /// Single place deciding which sub-widgets get (re)synced and how.
    /// Both the initial-open and `Event::ScriptReapply`/`Event::LiveEdit` paths route here.
    ///
    /// `AppSettings` is missing from `AfterReapply` on purpose, since it
    /// restores itself inline from `on_after_apply` to avoid the flicker
    /// the late path used to produce. `AccountSettings` still needs the
    /// late path for its `script_apply_eval`-driven bits (button colors,
    /// avatar), cuz those can't run from inside `on_after_apply`.
    fn populate_subwidgets(
        &mut self,
        cx: &mut Cx,
        mode: PopulateMode,
        profile: Option<UserProfile>,
        app_state: &AppState,
    ) {
        match mode {
            PopulateMode::Initial => {
                self.view.account_settings(cx, ids!(account_settings)).populate(cx, profile);
                self.view.encryption_settings(cx, ids!(encryption_settings)).populate(cx, app_state.recovery_state);
                self.view.app_settings(cx, ids!(app_settings)).populate(cx, &app_state.app_prefs);
                self.view.notification_settings(cx, ids!(notification_settings)).populate(cx, &app_state.app_prefs);
                self.view.privacy_settings(cx, ids!(privacy_settings)).populate(cx);
                self.view.room_directory_settings(cx, ids!(room_directory_settings)).populate(cx);
            }
            PopulateMode::AfterReapply => {
                self.view.account_settings(cx, ids!(account_settings)).restore_after_reapply(cx);
            }
        }
    }
}

impl SettingsScreenRef {
    /// See [`SettingsScreen::populate()`].
    pub fn populate(&self, cx: &mut Cx, own_profile: Option<UserProfile>, app_state: &AppState) {
        let Some(mut inner) = self.borrow_mut() else { return; };
        inner.populate(cx, own_profile, app_state);
    }

    /// Smoothly scrolls the settings back up to their top.
    pub fn scroll_to_top(&self, cx: &mut Cx) {
        let Some(inner) = self.borrow() else { return };
        inner.view.view(cx, ids!(scroll_view)).smooth_scroll_to(cx, Vec2d::default());
    }
}

/// Actions that are handled by the SettingsScreen widget.
///
/// This is NOT a widget action.
#[derive(Debug)]
pub enum SettingsScreenAction {
    /// Scrolls the shown settings down to the notifications settings.
    RevealNotificationSettings,
}

