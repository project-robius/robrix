//! An "About Robrix" section within the SettingsScreen.
//!
//! Shows the app version and a set of external links (e.g., privacy policy).

use makepad_widgets::*;
use crate::{app::PositiveConfirmationModalAction, settings::is_settings_screen_shown, shared::{confirmation_modal::ConfirmationModalContent, popup_list::{enqueue_popup_notification, PopupKind}}, sliding_sync::{MatrixRequest, submit_async_request}, utils::{self, open_url}};

const HOMEPAGE_URL: &str = "https://robrix.app";
pub const PRIVACY_POLICY_URL: &str = "https://robrix.app/privacy/";
pub const TERMS_OF_USE_URL: &str = "https://robrix.app/terms/";
const SOURCE_URL: &str = "https://github.com/project-robius/robrix";
const NEW_ISSUE_URL: &str = "https://github.com/project-robius/robrix/issues/new";

const ROBRIX_VERSION: &str = env!("CARGO_PKG_VERSION");
const ROBRIX_GIT_COMMIT_HASH: &str = env!("ROBRIX_GIT_COMMIT_HASH");
const ROBRIX_GIT_COMMIT_URL: &str = env!("ROBRIX_GIT_COMMIT_URL");
const MATRIX_SDK_VERSION: &str = env!("MATRIX_SDK_VERSION");
const MATRIX_SDK_GIT_REV: &str = env!("MATRIX_SDK_GIT_REV");
const TESTFLIGHT_BUILD_NUMBER: &str = env!("TESTFLIGHT_BUILD_NUMBER");
const MATRIX_SDK_URL: &str = env!("MATRIX_SDK_URL");

const ROBRIX_PREFIX: &str = "Robrix: ";
const TESTFLIGHT_PREFIX: &str = "TestFlight build: ";
const SDK_PREFIX: &str = "Matrix Rust SDK: ";

const TROUBLESHOOTING_DESCRIPTION: &str = "<ul>\
<li>Clearing the cache discards every room's locally-stored events and re-fetches them from your homeserver. \
None of your messages are deleted. Try this if a room is stuck and won't show new messages.</li>\
<li>To gather diagnostics for one specific room, right-click (or long-press) that room \
in the rooms list and choose 'Copy Room Diagnostics'.</li>\
</ul>";


script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.VersionHtml = mod.widgets.MessageHtml {
        width: Fill, height: Fit
        font_size: 11.5
        margin: Inset {top: 4}
        body: ""
    }

    // The About category of the settings screen: version info and external links.
    mod.widgets.AboutSettings = #(AboutSettings::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down

        mod.widgets.SettingsGroupTitle { text: "Version" }
        mod.widgets.SettingsCard {
            version_setting := mod.widgets.SettingsItem {
                padding: Inset{left: 16.5, right: 16.5, top: 8, bottom: 8}

                robrix_version_row := View {
                    width: Fill, height: Fit
                    flow: Right,
                    spacing: 10
                    margin: Inset{top: 3, bottom: 3}

                    copy_robrix_version_button := mod.widgets.SmallCopyButton { enable_long_press: true }
                    robrix_version_html := mod.widgets.VersionHtml {}
                }

                testflight_row := View {
                    visible: false,
                    width: Fill, height: Fit
                    flow: Right,
                    spacing: 10
                    margin: Inset{top: 3, bottom: 3}

                    copy_testflight_button := mod.widgets.SmallCopyButton { enable_long_press: true }
                    testflight_html := mod.widgets.VersionHtml {}
                }

                sdk_version_row := View {
                    width: Fill, height: Fit
                    flow: Right,
                    spacing: 10
                    margin: Inset{top: 3, bottom: 3}

                    copy_sdk_version_button := mod.widgets.SmallCopyButton { enable_long_press: true }
                    sdk_version_html := mod.widgets.VersionHtml {}
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Privacy & legal" }
        mod.widgets.SettingsCard {
            privacy_policy_setting := mod.widgets.SettingsItem {
                padding: Inset{left: 16.5, right: 16.5, top: 11.5, bottom: 11.5}
                View {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true},
                    align: Align{y: 0.5},
                    spacing: 15,
                    wrap_spacing: 2

                    privacy_policy_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_EXTERNAL_LINK)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "View Privacy Policy"
                    }

                    terms_of_use_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_EXTERNAL_LINK)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "View Terms of Use"
                    }
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Project & support" }
        mod.widgets.SettingsCard {
            project_links_setting := mod.widgets.SettingsItem {
                padding: Inset{left: 16.5, right: 16.5, top: 11.5, bottom: 11.5}
                View {
                    width: Fill, height: Fit
                    flow: Flow.Right{wrap: true},
                    align: Align{y: 0.5},
                    spacing: 15,
                    wrap_spacing: 2

                    homepage_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_EXTERNAL_LINK)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Robrix Homepage"
                    }

                    source_button := RobrixIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_EXTERNAL_LINK)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Source Code (GitHub)"
                    }

                    issues_button := RobrixNegativeIconButton {
                        min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                        padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                        margin: Inset{top: 5, bottom: 5}
                        draw_icon.svg: (ICON_EXTERNAL_LINK)
                        icon_walk: Walk{width: 16, height: 16}
                        text: "Report an Issue"
                    }
                }
            }
        }

        mod.widgets.SettingsGroupTitle { text: "Troubleshooting" }
        mod.widgets.SettingsCard {
            clear_cache_setting := mod.widgets.SettingsItem {
                padding: Inset{left: 16.5, right: 16.5, top: 11.5, bottom: 6}
                clear_cache_button := RobrixNegativeIconButton {
                    min_height: mod.widgets.SETTINGS_BUTTON_HEIGHT,
                    padding: Inset{top: 10, bottom: 10, left: 12, right: 15}
                    margin: Inset{top: 5, bottom: 5}
                    draw_icon.svg: (ICON_TRASH)
                    icon_walk: Walk{width: 16, height: 16}
                    text: "Clear Cache and Reload"
                }

                troubleshooting_description := mod.widgets.SettingsInfoList {
                    body: "" // see TROUBLESHOOTING_DESCRIPTION
                }
            }
        }
    }
}


/// The About / Help section of the SettingsScreen.
#[derive(Script, Widget)]
pub struct AboutSettings {
    #[deref] view: View,
}

impl ScriptHook for AboutSettings {
    fn on_after_apply(
        &mut self,
        vm: &mut ScriptVm,
        _apply: &Apply,
        _scope: &mut Scope,
        _value: ScriptValue,
    ) {
        let cx = vm.cx_mut();
        Self::populate_text(cx, &self.view);
    }
}

impl Widget for AboutSettings {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        if !is_settings_screen_shown(scope) {
            return;
        }

        if let Event::Actions(actions) = event {
            for action in actions {
                if let HtmlLinkAction::Clicked { url, .. } = action.as_widget_action().cast() {
                    if !url.is_empty() {
                        open_url(&url);
                    }
                }
            }
            self.handle_actions(cx, actions);
        }

        // Handle hovers/long-presses over various buttons, which can only happen on these events.
        if !matches!(event, Event::MouseMove(_) | Event::MouseLeave(_) | Event::LongPress(_)) {
            return;
        }
        let robrix_btn = self.view.button(cx, ids!(copy_robrix_version_button));
        Self::handle_copy_tooltip(cx, event, &robrix_btn, "Copy Robrix version");
        if !TESTFLIGHT_BUILD_NUMBER.is_empty() {
            let testflight_btn = self.view.button(cx, ids!(copy_testflight_button));
            Self::handle_copy_tooltip(cx, event, &testflight_btn, "Copy TestFlight build");
        }
        let sdk_btn = self.view.button(cx, ids!(copy_sdk_version_button));
        Self::handle_copy_tooltip(cx, event, &sdk_btn, "Copy Matrix SDK version");
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl AboutSettings {
    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.view.button(cx, ids!(copy_robrix_version_button)).clicked(actions) {
            Self::copy_with_toast(cx, &robrix_plaintext(), "Copied Robrix version.");
        }
        if !TESTFLIGHT_BUILD_NUMBER.is_empty()
            && self.view.button(cx, ids!(copy_testflight_button)).clicked(actions)
        {
            Self::copy_with_toast(cx, &testflight_plaintext(), "Copied TestFlight build ID.");
        }
        if self.view.button(cx, ids!(copy_sdk_version_button)).clicked(actions) {
            Self::copy_with_toast(cx, &sdk_plaintext(), "Copied Matrix SDK version.");
        }

        if self.view.button(cx, ids!(privacy_policy_button)).clicked(actions) {
            open_url(PRIVACY_POLICY_URL);
        }
        if self.view.button(cx, ids!(terms_of_use_button)).clicked(actions) {
            open_url(TERMS_OF_USE_URL);
        }
        if self.view.button(cx, ids!(homepage_button)).clicked(actions) {
            open_url(HOMEPAGE_URL);
        }
        if self.view.button(cx, ids!(source_button)).clicked(actions) {
            open_url(SOURCE_URL);
        }
        if self.view.button(cx, ids!(clear_cache_button)).clicked(actions) {
            cx.action(PositiveConfirmationModalAction::Show(std::cell::RefCell::new(Some(
                ConfirmationModalContent {
                    title_text: "Clear Cache and Reload".into(),
                    body_text: "This clears every room's locally-cached events and re-fetches \
                        them from your homeserver.\n\n\
                        Use this if a room seems stuck and isn't showing new messages. \
                        None of your messages will be deleted.".into(),
                    accept_button_text: Some("Clear Cache".into()),
                    on_accept_clicked: Some(Box::new(|_cx| {
                        submit_async_request(MatrixRequest::ClearEventCache);
                    })),
                    ..Default::default()
                }
            ))));
        }
        if self.view.button(cx, ids!(issues_button)).clicked(actions) {
            open_url(NEW_ISSUE_URL);
        }
    }

    fn populate_text(cx: &mut Cx, view: &View) {
        view.html(cx, ids!(robrix_version_html))
            .set_text(cx, &robrix_html());
        view.html(cx, ids!(sdk_version_html))
            .set_text(cx, &sdk_html());

        view.html(cx, ids!(troubleshooting_description))
            .set_text(cx, TROUBLESHOOTING_DESCRIPTION);

        // Only show the TestFlight row if testflight env var is set.
        let has_testflight = !TESTFLIGHT_BUILD_NUMBER.is_empty();
        view.view(cx, ids!(testflight_row)).set_visible(cx, has_testflight);
        if has_testflight {
            view.html(cx, ids!(testflight_html))
                .set_text(cx, &testflight_html());
        }
    }

    fn copy_with_toast(cx: &mut Cx, payload: &str, success_msg: &str) {
        cx.copy_to_clipboard(payload);
        enqueue_popup_notification(success_msg.to_string(), PopupKind::Success, Some(3.0));
    }

    fn handle_copy_tooltip(cx: &mut Cx, event: &Event, button: &ButtonRef, tooltip_text: &str) {
        let area = button.area();
        match event.hits(cx, area) {
            hit @ (Hit::FingerHoverIn(_) | Hit::FingerLongPress(_)) => {
                if let Hit::FingerLongPress(_) = hit {
                    utils::long_press_feedback(cx);
                }
                cx.widget_action(
                    button.widget_uid(),
                    TooltipAction::HoverIn {
                        text: tooltip_text.to_string(),
                        widget_rect: area.rect(cx),
                        options: CalloutTooltipOptions {
                            position: TooltipPosition::Top,
                            ..Default::default()
                        },
                    },
                );
            }
            Hit::FingerHoverOut(_) => {
                cx.widget_action(button.widget_uid(), TooltipAction::HoverOut);
            }
            _ => {}
        }
    }
}

fn robrix_html() -> String {
    let value = robrix_plaintext();
    if ROBRIX_GIT_COMMIT_URL.is_empty() {
        format!("<b>{ROBRIX_PREFIX}</b>{value}")
    } else {
        format!("<b>{ROBRIX_PREFIX}</b><a href=\"{ROBRIX_GIT_COMMIT_URL}\">{value}</a>")
    }
}

fn robrix_plaintext() -> String {
    if ROBRIX_GIT_COMMIT_HASH.is_empty() {
        format!("v{ROBRIX_VERSION}")
    } else {
        format!("v{ROBRIX_VERSION} ({ROBRIX_GIT_COMMIT_HASH})")
    }
}

fn testflight_html() -> String {
    format!("<b>{TESTFLIGHT_PREFIX}</b>{}", testflight_plaintext())
}

fn testflight_plaintext() -> String {
    TESTFLIGHT_BUILD_NUMBER.to_string()
}

fn sdk_html() -> String {
    let value = sdk_plaintext();
    if MATRIX_SDK_URL.is_empty() {
        format!("<b>{SDK_PREFIX}</b>{value}")
    } else {
        format!("<b>{SDK_PREFIX}</b><a href=\"{MATRIX_SDK_URL}\">{value}</a>")
    }
}

fn sdk_plaintext() -> String {
    sdk_value_text()
}

fn sdk_value_text() -> String {
    if MATRIX_SDK_GIT_REV.is_empty() {
        format!("v{MATRIX_SDK_VERSION}")
    } else {
        format!("v{MATRIX_SDK_VERSION} ({MATRIX_SDK_GIT_REV})")
    }
}
