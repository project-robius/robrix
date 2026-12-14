//! A section of the user profile pane that lists the devices (sessions) that a user is logged in on,
//! and whether each of them is verified.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use makepad_widgets::*;
use matrix_sdk::{encryption::identities::Device, ruma::{OwnedDeviceId, OwnedUserId, UserId}, Client};

use crate::{
    shared::collapsible_header::{CollapsibleHeaderAction, CollapsibleHeaderWidgetExt},
    sliding_sync::{submit_async_request, MatrixRequest},
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A small colored tag, e.g., one that shows whether a device is verified.
    let DeviceTag = RoundedView {
        visible: false
        width: Fit, height: Fit
        padding: Inset{top: 3, bottom: 3, left: 6, right: 7}
        flow: Flow.Right{row_align: RowAlign.Baseline}
        // The icon is narrower than its box, which makes this space look a bit wider.
        spacing: 3
        show_bg: true
        draw_bg +: {
            border_radius: 4.0
        }
    }

    let DeviceTagLabel = Label {
        width: Fit, height: Fit
        padding: 0
        draw_text +: {
            text_style: MESSAGE_TEXT_STYLE { font_size: 9.5 },
        }
    }

    let DeviceTagIcon = Icon {
        // Centers it on the capital letters of the tag's text.
        baseline: Baseline.At(10.4)
        icon_walk: Walk{width: 12, height: 12}
    }

    let VerifiedTag = DeviceTag {
        draw_bg +: {
            color: (COLOR_BG_ACCEPT_GREEN)
        }
        DeviceTagIcon {
            draw_icon +: {
                svg: (VERIFICATION_YES)
                color: (COLOR_FG_ACCEPT_GREEN)
            }
        }
        tag_label := DeviceTagLabel {
            draw_text +: {
                color: (COLOR_FG_ACCEPT_GREEN)
            }
            text: "Verified"
        }
    }

    let UnverifiedTag = DeviceTag {
        draw_bg +: {
            color: (COLOR_BG_DANGER_RED)
        }
        DeviceTagIcon {
            draw_icon +: {
                svg: (VERIFICATION_NO)
                color: (COLOR_FG_DANGER_RED)
            }
        }
        tag_label := DeviceTagLabel {
            draw_text +: {
                color: (COLOR_FG_DANGER_RED)
            }
            text: "Unverified"
        }
    }

    // A single device in the list of a user's devices.
    let UserDeviceRow = RoundedView {
        width: Fill, height: Fit
        flow: Down
        spacing: 5
        padding: 10
        show_bg: true
        draw_bg +: {
            color: (COLOR_SETTINGS_LIST_BG)
            border_radius: 4.0
        }

        // The device's name and whether it's the device we're using right now,
        // which wrap onto more lines when they don't fit on one.
        name_view := View {
            width: Fill, height: Fit
            // Trims the space above the name's capital letters,
            // so they're as far from the top of the row as the tags are from its bottom.
            margin: Inset{top: -3.5}
            flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline}
            spacing: 8
            wrap_spacing: 4

            // Hidden for a device without a name, which is common for other users' devices.
            device_name := Label {
                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}, height: Fit
                padding: 0
                flow: Flow.Right{wrap: true}
                max_lines: 3
                text_overflow: Ellipsis
                draw_text +: {
                    color: (COLOR_TEXT_TITLE),
                    text_style: USERNAME_TEXT_STYLE { font_size: 10.5 },
                }
            }

            this_device_tag := DeviceTag {
                // Gives back the space trimmed above the name, as this tag has no space above it to trim.
                margin: Inset{top: 3.5}
                padding: Inset{top: 3, bottom: 3, left: 7, right: 7}
                draw_bg +: {
                    color: (COLOR_BG_INFO_BLUE)
                }
                DeviceTagLabel {
                    draw_text +: {
                        color: (COLOR_FG_INFO_BLUE)
                    }
                    text: "This device"
                }
            }
        }

        // The device ID and whether it's verified, which wrap onto more lines when they don't fit on one.
        View {
            width: Fill, height: Fit
            flow: Flow.Right{wrap: true, row_align: RowAlign.Baseline}
            spacing: 8
            wrap_spacing: 4

            device_id := Label {
                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 1.0}}, height: Fit
                padding: 0
                flow: Flow.Right{wrap: true}
                max_lines: 2
                text_overflow: Ellipsis
                draw_text +: {
                    color: (MESSAGE_TEXT_COLOR),
                    text_style: theme.font_code { font_size: 9.5 },
                }
            }

            verified_tag := VerifiedTag {}
            unverified_tag := UnverifiedTag {}
        }
    }

    mod.widgets.UserDevicesSection = #(UserDevicesSection::register_widget(vm)) {
        width: Fill, height: Fit
        flow: Down
        spacing: 20

        LineH { padding: 15 }

        View {
            width: Fill, height: Fit
            flow: Down
            spacing: 10
            padding: Inset{left: 10, right: 10, bottom: 10}

            Label {
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    text_style: USERNAME_TEXT_STYLE { font_size: 11.5 },
                    color: (COLOR_TEXT_TITLE)
                }
                text: "Devices"
            }

            loading_view := View {
                visible: false
                width: Fill, height: Fit
                flow: Right
                spacing: 8
                align: Align{y: 0.5}

                LoadingSpinner {
                    width: 16, height: 16
                    draw_bg.color: (COLOR_ACTIVE_PRIMARY)
                }
                Label {
                    width: Fill, height: Fit
                    draw_text +: {
                        color: (MESSAGE_TEXT_COLOR),
                        text_style: MESSAGE_TEXT_STYLE { font_size: 10.5 },
                    }
                    text: "Loading devices..."
                }
            }

            // Shown instead of the devices if there are none, or if we couldn't get them.
            status_label := Label {
                visible: false
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    color: (MESSAGE_TEXT_COLOR),
                    text_style: MESSAGE_TEXT_STYLE { font_size: 10.5 },
                }
            }

            // The header that expands the list of devices, next to a tag that says how many are unverified.
            // The tag is centered on the header rather than lined up with its text, since both of them are boxes.
            summary_view := View {
                visible: false
                width: Fill, height: Fit
                flow: Flow.Right{wrap: true, row_align: RowAlign.Center}
                spacing: 8
                wrap_spacing: 6

                devices_header := CollapsibleHeader {
                    width: Fit, height: 30
                    margin: 0
                    padding: Inset{left: 5, right: 12, top: 5, bottom: 5}
                    // Most people don't need to see each device, so the list starts out collapsed.
                    starts_expanded: false
                    draw_bg +: { color: (COLOR_BG_LAVENDER) }
                    collapse_icon +: { draw_bg +: { color: (ROOM_NAME_TEXT_COLOR) } }
                    label +: {
                        width: Fit
                        draw_text +: { color: (ROOM_NAME_TEXT_COLOR) }
                    }
                }

                summary_verified_tag := VerifiedTag {}
                summary_unverified_tag := UnverifiedTag {}
            }

            // A FlatList can't be hidden by itself, so we show or hide this view around it instead.
            devices_list_view := View {
                visible: false
                width: Fill, height: Fit

                devices_list := FlatList {
                    width: Fill, height: Fit
                    flow: Down
                    spacing: 6
                    scroll_bars: ScrollBars { show_scroll_x: false, show_scroll_y: false }

                    device_row := UserDeviceRow {}
                }
            }
        }
    }
}


/// A device (session) that a user is logged in on.
#[derive(Clone, Debug)]
pub struct UserDevice {
    pub device_id: OwnedDeviceId,
    /// The device's name, which many homeservers don't share with other users.
    pub display_name: Option<String>,
    /// Whether this device's owner has verified it, or we verified it ourselves.
    pub is_verified: bool,
    /// Whether this is the device that we're logged in on right now.
    pub is_this_device: bool,
}
impl UserDevice {
    pub fn new(device: &Device, client: &Client) -> Self {
        let is_ours = client.user_id() == Some(device.user_id());
        Self {
            device_id: device.device_id().to_owned(),
            display_name: device.display_name()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(ToOwned::to_owned),
            // We always trust the keys of the device we're logged in on,
            // so only our own cross-signing identity can verify one of our devices.
            is_verified: device.is_cross_signed_by_owner() || (!is_ours && device.is_locally_trusted()),
            is_this_device: is_ours && client.device_id() == Some(device.device_id()),
        }
    }
}

/// Actions sent from background tasks to the UI about the devices of users.
#[derive(Debug)]
pub enum UserDevicesAction {
    /// The devices of the given user, which can be empty.
    Fetched {
        user_id: OwnedUserId,
        devices: Vec<UserDevice>,
        /// Whether the SDK keeps this user's devices up to date and tells us when they change,
        /// which it does for ourselves and everyone that we share an encrypted room with.
        is_tracked: bool,
    },
    /// We couldn't get the devices of the given user.
    FetchFailed {
        user_id: OwnedUserId,
    },
    /// The devices of these users changed, e.g., one of them logged in on a new device or verified one.
    Changed(BTreeSet<OwnedUserId>),
    /// The devices of any user may have changed, e.g., because one of them logged out of a device.
    AllChanged,
}

/// The most users whose devices we keep in [`RECENT_USER_DEVICES`].
const MAX_RECENT_USERS: usize = 3;

/// The devices of a user that we showed recently.
#[derive(Clone)]
struct RecentUserDevices {
    user_id: OwnedUserId,
    /// The user's devices, or `None` if we haven't gotten them yet.
    devices: Option<Rc<[UserDevice]>>,
    /// Whether the SDK tells us when this user's devices change, as in [`UserDevicesAction::Fetched`].
    is_tracked: bool,
}

thread_local! {
    /// The devices of the users that we showed most recently, most recent first.
    ///
    /// We keep these users' devices up to date for as long as they're here, but not anyone else's.
    static RECENT_USER_DEVICES: RefCell<Vec<RecentUserDevices>> = const { RefCell::new(Vec::new()) };
}

/// Makes the given user the most recently shown one, forgetting the least recent ones beyond the limit,
/// and returns what we know about their devices.
fn show_recent_user(user_id: &UserId) -> RecentUserDevices {
    RECENT_USER_DEVICES.with_borrow_mut(|recent| {
        if let Some(index) = recent.iter().position(|recent_user| recent_user.user_id == *user_id) {
            recent[..=index].rotate_right(1);
        } else {
            recent.insert(0, RecentUserDevices { user_id: user_id.to_owned(), devices: None, is_tracked: false });
            recent.truncate(MAX_RECENT_USERS);
        }
        recent[0].clone()
    })
}

/// Keeps the devices of the users that we showed recently up to date.
///
/// This must see every [`UserDevicesAction`], even while no user profile is shown.
pub fn handle_user_devices_action(_cx: &mut Cx, action: &UserDevicesAction) {
    RECENT_USER_DEVICES.with_borrow_mut(|recent| match action {
        UserDevicesAction::Fetched { user_id, devices, is_tracked } => {
            if let Some(recent_user) = recent.iter_mut().find(|recent_user| recent_user.user_id == *user_id) {
                recent_user.devices = Some(devices.as_slice().into());
                recent_user.is_tracked = *is_tracked;
            }
        }
        UserDevicesAction::FetchFailed { .. } => {}
        UserDevicesAction::Changed(user_ids) => recent.iter()
            .filter(|recent_user| user_ids.contains(&recent_user.user_id))
            .for_each(refetch_recent_user_devices),
        UserDevicesAction::AllChanged => recent.iter().for_each(refetch_recent_user_devices),
    });
}

/// Gets the devices of a user that we showed recently again, after they changed.
fn refetch_recent_user_devices(recent_user: &RecentUserDevices) {
    // The store already has their changed devices, so there's no need to ask the homeserver.
    submit_async_request(MatrixRequest::GetUserDevices { user_id: recent_user.user_id.clone(), query_server: false });
}

/// Forgets the devices of all the users that we showed recently.
pub fn clear_user_devices_cache(_cx: &mut Cx) {
    RECENT_USER_DEVICES.with_borrow_mut(|recent| recent.clear());
}

/// What we know about the devices of the user that a [`UserDevicesSection`] shows.
#[derive(Default)]
enum UserDevicesState {
    /// We're fetching the user's devices.
    #[default]
    Loading,
    /// The user's devices, which can be empty.
    Loaded(Rc<[UserDevice]>),
    /// We couldn't get the user's devices.
    Failed,
}

/// A section of the user profile pane that shows the devices that a user is logged in on.
#[derive(Script, ScriptHook, Widget)]
pub struct UserDevicesSection {
    #[deref] view: View,
    /// The user whose devices this section shows.
    #[rust] user_id: Option<OwnedUserId>,
    /// The devices of the user that this section shows.
    #[rust] devices: UserDevicesState,
}

impl Widget for UserDevicesSection {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);

        if let Event::Actions(actions) = event {
            let devices_header = self.view.collapsible_header(cx, ids!(devices_header));
            if let Some(action) = actions.find_widget_action(devices_header.widget_uid())
                && let CollapsibleHeaderAction::Toggled = action.cast()
            {
                self.redraw(cx);
            }

            let Some(user_id) = self.user_id.as_deref() else { return };
            let mut needs_redraw = false;
            for action in actions {
                match action.downcast_ref() {
                    Some(UserDevicesAction::Fetched { user_id: fetched_user_id, devices, .. }) if fetched_user_id == user_id => {
                        self.devices = UserDevicesState::Loaded(devices.as_slice().into());
                        needs_redraw = true;
                    }
                    // Keep showing the devices that we already had, if any.
                    Some(UserDevicesAction::FetchFailed { user_id: failed_user_id }) if failed_user_id == user_id => {
                        if let UserDevicesState::Loading = self.devices {
                            self.devices = UserDevicesState::Failed;
                            needs_redraw = true;
                        }
                    }
                    _ => {}
                }
            }
            if needs_redraw {
                self.redraw(cx);
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let devices: &[UserDevice] = match &self.devices {
            UserDevicesState::Loaded(devices) => devices,
            _ => &[],
        };

        self.view.view(cx, ids!(loading_view)).set_visible(
            cx,
            self.user_id.is_some() && matches!(self.devices, UserDevicesState::Loading),
        );
        let status = match &self.devices {
            UserDevicesState::Loaded(_) if devices.is_empty() => Some("This user has no devices that support encryption."),
            UserDevicesState::Failed => Some("Couldn't load this user's devices."),
            _ => None,
        };
        let status_label = self.view.label(cx, ids!(status_label));
        status_label.set_visible(cx, status.is_some());
        if let Some(status) = status {
            status_label.set_text(cx, status);
        }

        self.view.view(cx, ids!(summary_view)).set_visible(cx, !devices.is_empty());
        if !devices.is_empty() {
            let num_unverified = devices.iter().filter(|device| !device.is_verified).count();
            self.view.label(cx, ids!(devices_header.label)).set_text(cx, &format!(
                "{} device{}",
                devices.len(),
                if devices.len() == 1 { "" } else { "s" },
            ));
            self.view.view(cx, ids!(summary_verified_tag)).set_visible(cx, num_unverified == 0);
            self.view.label(cx, ids!(summary_verified_tag.tag_label)).set_text(
                cx,
                if devices.len() == 1 { "Verified" } else { "All verified" },
            );
            self.view.view(cx, ids!(summary_unverified_tag)).set_visible(cx, num_unverified > 0);
            if num_unverified > 0 {
                self.view.label(cx, ids!(summary_unverified_tag.tag_label)).set_text(
                    cx,
                    &if devices.len() == 1 { String::from("Unverified") } else { format!("{num_unverified} unverified") },
                );
            }
        }
        let is_expanded = self.view.collapsible_header(cx, ids!(devices_header)).is_expanded();
        self.view.view(cx, ids!(devices_list_view)).set_visible(cx, is_expanded && !devices.is_empty());

        while let Some(subview) = self.view.draw_walk(cx, scope, walk).step() {
            // The list of devices is the only subview that we need to draw ourselves.
            let flat_list_ref = subview.as_flat_list();
            let Some(mut list) = flat_list_ref.borrow_mut() else {
                error!("!!! UserDevicesSection::draw_walk(): BUG: expected a FlatList widget, but got something else");
                continue;
            };
            for device in devices {
                let Some(row) = list.item(cx, LiveId::from_str(device.device_id.as_str()), id!(device_row)) else { continue };
                row.view(cx, ids!(name_view)).set_visible(cx, device.display_name.is_some() || device.is_this_device);
                let device_name = row.label(cx, ids!(device_name));
                device_name.set_visible(cx, device.display_name.is_some());
                device_name.set_text(cx, device.display_name.as_deref().unwrap_or_default());
                row.label(cx, ids!(device_id)).set_text(cx, device.device_id.as_str());
                row.view(cx, ids!(verified_tag)).set_visible(cx, device.is_verified);
                row.view(cx, ids!(unverified_tag)).set_visible(cx, !device.is_verified);
                row.view(cx, ids!(this_device_tag)).set_visible(cx, device.is_this_device);
                row.draw_all(cx, scope);
            }
            // Drop the rows of devices that we didn't draw this time, e.g., those of the previously-shown user.
            list.items.retain_visible();
        }
        DrawStep::done()
    }
}

impl UserDevicesSectionRef {
    /// Shows the devices of the given user, which we keep up to date while they're among the last few users shown.
    ///
    /// If they already were, this shows their devices right away.
    /// If the SDK doesn't tell us when their devices change, this also asks the homeserver for their latest devices.
    pub fn show_user(&self, cx: &mut Cx, user_id: OwnedUserId) {
        let Some(mut inner) = self.borrow_mut() else { return };
        let RecentUserDevices { devices, is_tracked, .. } = show_recent_user(&user_id);
        if devices.is_none() || !is_tracked {
            submit_async_request(MatrixRequest::GetUserDevices { user_id: user_id.clone(), query_server: true });
        }
        inner.devices = devices.map_or(UserDevicesState::Loading, UserDevicesState::Loaded);
        inner.user_id = Some(user_id);
        inner.redraw(cx);
    }

    /// Stops showing any user's devices.
    ///
    /// The user that this section showed is still among the last few users shown, whose devices we keep up to date.
    pub fn reset(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.user_id = None;
        inner.devices = UserDevicesState::Loading;
        inner.redraw(cx);
    }
}
