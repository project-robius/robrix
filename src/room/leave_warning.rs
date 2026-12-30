//! A warning about leaving a room or space that the user helps run,
//! which also makes them type a phrase before they can leave one that they created.

use std::time::{Duration, Instant};

use makepad_widgets::*;
use matrix_sdk::{Room, room::RoomMemberRole, ruma::{UserId, events::room::{member::MembershipState, power_levels::UserPowerLevel}}};
use tokio::{runtime::Handle, time::timeout};

use crate::{room_info_sync::num_joined_members, sliding_sync::is_offline, utils::{RoomNameId, has_only_soft_keyboard, human_readable_list}};

/// The smallest font size of a warning's headline, so that it's still easy to read.
const MIN_HEADLINE_FONT_SIZE: f64 = 10.0;
/// How many rooms we list by name for each role that the user has in the rooms within a space.
const MAX_LISTED_ROOMS: usize = 3;
/// How long the user might have to wait for a dialog while we find out who else is in the room.
const FETCH_MEMBERS_TIMEOUT: Duration = Duration::from_secs(2);
/// A second click within this time is part of a double click.
const DOUBLE_CLICK_TIMEOUT: Duration = Duration::from_millis(500);

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.LeaveBanner = set_type_default() do #(LeaveBanner::register_widget(vm)) {
        ..mod.widgets.RoundedView

        visible: false
        width: Fill, height: Fit
        flow: Right
        align: Align{y: 0.5}
        spacing: 12
        margin: Inset{top: 14}
        padding: Inset{left: 14, right: 14, top: 12, bottom: 12}

        show_bg: true
        draw_bg +: {
            color: (COLOR_BG_DANGER_RED)
            border_color: (COLOR_FG_DANGER_RED)
            border_size: 1.0
            border_radius: 4.0
        }

        icon_width: 24
        icon := Icon {
            width: Fit, height: Fit
            draw_icon +: {
                svg: (ICON_WARNING)
                color: (COLOR_FG_DANGER_RED)
            }
        }

        texts := View {
            width: Fill, height: Fit
            flow: Down, spacing: 5

            headline := Label {
                width: Fill, height: Fit, padding: 0
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    text_style: theme.font_bold {font_size: 12}
                    color: (COLOR_FG_DANGER_RED)
                }
            }
            details := Label {
                width: Fill, height: Fit, padding: 0
                flow: Flow.Right{wrap: true}
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 11}
                    color: (COLOR_TEXT_BODY)
                }
            }
        }
    }

    mod.widgets.LeaveWarning = set_type_default() do #(LeaveWarning::register_widget(vm)) {
        ..mod.widgets.View

        width: Fill, height: Fit
        flow: Down

        banner := mod.widgets.LeaveBanner {}

        // Shown instead of the regular banner if the user created what they're about to leave.
        creator_banner := mod.widgets.LeaveBanner {
            spacing: 16
            padding: Inset{left: 16, right: 16, top: 16, bottom: 16}
            draw_bg +: {
                color: (COLOR_BG_DANGER_RED_SOLID)
                border_size: 0.0
            }
            icon_width: 38
            icon +: { draw_icon +: { color: (COLOR_TEXT_ON_ACCENT) } }
            texts +: {
                headline +: {
                    draw_text +: {
                        text_style: theme.font_bold {font_size: 15}
                        color: (COLOR_TEXT_ON_ACCENT)
                    }
                }
                details +: { draw_text +: { color: (COLOR_TEXT_ON_ACCENT) } }
            }
        }

        phrase_view := View {
            visible: false
            width: Fill, height: Fit
            flow: Down, spacing: 4
            margin: Inset{top: 14}

            phrase_label := ModalBody {}
            phrase_input := RobrixTextInput {
                empty_text: "Type it here..."
                // Pressing Return after typing something else does nothing, so the user can fix it right away.
                keep_focus_on_submit: true,
                autocapitalize: None,
                autocorrect: Disabled,
                draw_text +: {
                    text_style: REGULAR_TEXT {font_size: 12}
                    color: (COLOR_MODAL_INPUT_TEXT)
                }
            }
        }
    }
}

/// The current user's role in a room or space, from the least to the most responsible for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum OwnRole {
    #[default]
    Member,
    Moderator,
    Admin,
    /// Someone else created the room, but made the user one of its creators too.
    CoCreator,
    Creator,
}
impl OwnRole {
    /// Whether the user has to confirm twice that they want to leave, not just once.
    pub fn needs_second_confirmation(self) -> bool {
        self > Self::Member
    }

    /// Whether the user also has to type a phrase to confirm that.
    fn needs_typed_phrase(self) -> bool {
        self >= Self::CoCreator
    }
}

/// Who'd be left in a room or space once the user leaves it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WhoStays {
    /// Someone who's able to manage it, as far as we know.
    #[default]
    Admins,
    /// Only people who can't manage it.
    NoAdmins,
    /// Nobody, which means that nobody can join it anymore.
    Nobody,
}

/// What leaving a room or space would mean for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeaveImpact {
    pub own_role: OwnRole,
    who_stays: WhoStays,
}
impl LeaveImpact {
    /// Works out what it'd mean for the given room if the user left it.
    pub async fn of_leaving(room: &Room) -> Self {
        // Everyone in a DM is usually an admin of it, so that doesn't mean that the user runs it.
        if room.active_members_count() <= 2 && room.is_direct().await.unwrap_or(false) {
            return Self::default();
        }
        let own_user_id = room.own_user_id();
        let creators = room.creators().unwrap_or_default();
        let power_levels = room.power_levels_or_default().await;
        let role_for = |power_level: UserPowerLevel| match RoomMemberRole::suggested_role_for_power_level(power_level) {
            RoomMemberRole::Creator | RoomMemberRole::Administrator => OwnRole::Admin,
            RoomMemberRole::Moderator => OwnRole::Moderator,
            RoomMemberRole::User => OwnRole::Member,
        };
        let is_admin = |user_id: &UserId| role_for(power_levels.for_user(user_id)) == OwnRole::Admin;

        let own_role = match creators.iter().position(|creator| creator == own_user_id) {
            Some(0) => OwnRole::Creator,
            Some(_) => OwnRole::CoCreator,
            None => role_for(power_levels.for_user(own_user_id)),
        };
        if !own_role.needs_second_confirmation() {
            return Self::default();
        }
        if own_role >= OwnRole::Admin || room.joined_members_count() == 1 {
            fetch_missing_members(room).await;
        }

        let who_stays = if num_joined_members(room) == 1 {
            WhoStays::Nobody
        } else if is_admin(own_user_id) && role_for(power_levels.users_default.into()) != OwnRole::Admin {
            let mut who_stays = WhoStays::NoAdmins;
            for user_id in power_levels.users.keys().chain(&creators) {
                if user_id != own_user_id && is_admin(user_id) && might_be_joined(room, user_id).await {
                    who_stays = WhoStays::Admins;
                    break;
                }
            }
            who_stays
        } else {
            WhoStays::Admins
        };
        Self { own_role, who_stays }
    }

    /// Whether nobody would be left in a room that the user helps run, so that nobody could ever join it again.
    pub fn leaves_nobody_behind(self) -> bool {
        self.who_stays == WhoStays::Nobody
    }
}

/// Fetches the given room's members if we might not know all of them yet, unless that takes too long.
async fn fetch_missing_members(room: &Room) {
    if room.are_members_synced() || is_offline() { return }
    let fetch_task = Handle::current().spawn({
        let room = room.clone();
        async move { room.sync_members().await }
    });
    // This only stops waiting for the task, as something else might need the members too.
    if !matches!(timeout(FETCH_MEMBERS_TIMEOUT, fetch_task).await, Ok(Ok(Ok(())))) {
        warning!("Couldn't find out who else is in room {} before asking the user to confirm leaving it.", room.room_id());
    }
}

/// Returns `false` only if we know that the given user isn't in the given room.
async fn might_be_joined(room: &Room, user_id: &UserId) -> bool {
    match room.get_member_no_sync(user_id).await {
        Ok(Some(member)) => *member.membership() == MembershipState::Join,
        Ok(None) => !room.were_members_synced(),
        Err(_) => true,
    }
}

/// The box with an icon, a headline, and details that a [`LeaveWarning`] shows.
#[derive(Script, ScriptHook, Widget)]
struct LeaveBanner {
    #[deref] view: View,
    /// How wide the icon is if there's enough space.
    #[live] icon_width: f64,
}

impl Widget for LeaveBanner {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.view.visible {
            let width = cx.peek_walk_turtle(walk).size.x;
            self.scale_to_fit(cx, width);
        }
        self.view.draw_walk(cx, scope, walk)
    }
}

impl LeaveBanner {
    /// Shrinks the icon and headline together if the headline takes up fewer lines that way.
    fn scale_to_fit(&mut self, cx: &mut Cx2d, width: f64) {
        let headline = self.view.label(cx, ids!(headline));
        let Some(mut headline) = headline.borrow_mut() else { return };
        let text = headline.text();
        let Layout { padding, spacing, .. } = self.view.layout;
        let row_width = width - padding.left - padding.right - spacing;
        let mut num_lines_at = |scale: f64| {
            let headline_width = row_width / scale - self.icon_width;
            headline.draw_text.layout(cx, 0.0, 0.0, Some(headline_width as f32), true, Align::default(), &text).rows.len()
        };
        let min_scale = MIN_HEADLINE_FONT_SIZE / headline.draw_text.text_style.font_size as f64;
        let fewest_lines = num_lines_at(min_scale);
        // Out of all sizes with that few lines, we pick the largest one.
        let scale = (0..20)
            .map(|step| 1.0 - (1.0 - min_scale) * step as f64 / 20.0)
            .find(|scale| num_lines_at(*scale) == fewest_lines)
            .unwrap_or(min_scale);

        headline.draw_text.font_scale = scale as f32;
        let icon_width = self.icon_width * scale;
        let mut icon = self.view.widget(cx, ids!(icon));
        script_apply_eval!(cx, icon, { icon_walk +: { width: #(icon_width) } });
    }
}

/// Warns the user about leaving a room or space that they help run, and asks them to confirm that.
///
/// This is part of the dialogs for leaving a room or space, which show it above their buttons.
#[derive(Script, ScriptHook, Widget)]
pub struct LeaveWarning {
    #[deref] view: View,

    /// What the user has to type to confirm that they want to leave,
    /// which is only set if they created anything that they're leaving.
    #[rust] phrase: Option<String>,
    #[rust] is_phrase_focus_pending: bool,
    /// When we started asking the user to confirm that they want to leave.
    #[rust] confirmation_start: Option<Instant>,
}

impl Widget for LeaveWarning {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let step = self.view.draw_walk(cx, scope, walk);
        // A just-shown input has no area until it's drawn, so we can't focus it any earlier.
        if std::mem::take(&mut self.is_phrase_focus_pending) {
            self.view.text_input(cx, ids!(phrase_input)).set_key_focus(cx);
        }
        step
    }
}

impl LeaveWarning {
    /// Shows a warning if the user helps run the given room or space, or any of the given rooms
    /// within that space that they're also leaving.
    fn show(&mut self, cx: &mut Cx, impact: LeaveImpact, is_space: bool, rooms_within: &[(RoomNameId, LeaveImpact)]) {
        self.hide(cx);
        let highest_role = rooms_within.iter().map(|(_, impact)| impact.own_role).fold(impact.own_role, OwnRole::max);
        if !highest_role.needs_second_confirmation() { return }
        self.phrase = highest_role.needs_typed_phrase()
            .then(|| format!("leave this {}", if is_space { "space" } else { "room" }));
        let (headline, details) = warning_text(impact, is_space, rooms_within);
        let banner = self.view.widget(cx, if self.phrase.is_some() { ids!(creator_banner) } else { ids!(banner) });
        banner.set_visible(cx, true);
        banner.label(cx, ids!(headline)).set_text(cx, &headline);
        banner.label(cx, ids!(details)).set_text(cx, &details);
    }

    fn hide(&mut self, cx: &mut Cx) {
        // The text input won't get its focus-lost event once it's hidden, so we hide its keyboard ourselves.
        if self.view.text_input(cx, ids!(phrase_input)).key_focus(cx) {
            cx.hide_text_ime();
            cx.set_key_focus(Area::Empty);
        }
        for view in [ids!(banner), ids!(creator_banner), ids!(phrase_view)] {
            self.view.widget(cx, view).set_visible(cx, false);
        }
        self.phrase = None;
        self.is_phrase_focus_pending = false;
        self.confirmation_start = None;
        self.redraw(cx);
    }

    /// Starts asking the user to confirm that they want to leave,
    /// which includes typing a phrase if they created anything that they're leaving.
    fn start_confirmation(&mut self, cx: &mut Cx) {
        self.confirmation_start = Some(Instant::now());
        let Some(phrase) = self.phrase.as_ref() else { return };
        self.view.view(cx, ids!(phrase_view)).set_visible(cx, true);
        self.view.label(cx, ids!(phrase_label)).set_text(cx, &format!("To confirm, type \"{phrase}\" below:"));
        self.view.text_input(cx, ids!(phrase_input)).set_text(cx, "");
        self.is_phrase_focus_pending = !has_only_soft_keyboard(cx);
        self.redraw(cx);
    }

    /// Returns whether the user has typed the phrase that they have to, if any.
    fn is_phrase_typed(&self, cx: &Cx) -> bool {
        self.phrase.as_ref().is_none_or(|phrase|
            lowercase_letters(&self.view.text_input(cx, ids!(phrase_input)).text()) == lowercase_letters(phrase)
        )
    }
}

impl LeaveWarningRef {
    /// See [`LeaveWarning::show()`].
    pub fn show(&self, cx: &mut Cx, impact: LeaveImpact, is_space: bool, rooms_within: &[(RoomNameId, LeaveImpact)]) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.show(cx, impact, is_space, rooms_within);
    }

    /// Hides the warning, along with anything that the user typed.
    pub fn hide(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.hide(cx);
    }

    /// See [`LeaveWarning::start_confirmation()`].
    pub fn start_confirmation(&self, cx: &mut Cx) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.start_confirmation(cx);
    }

    /// Returns the title for a dialog that's asking the user to confirm that they want to leave.
    pub fn confirmation_title(&self) -> &'static str {
        if self.borrow().is_some_and(|inner| inner.phrase.is_some()) {
            "Are you absolutely sure?"
        } else {
            "Are you sure?"
        }
    }

    /// See [`LeaveWarning::is_phrase_typed()`].
    pub fn is_phrase_typed(&self, cx: &Cx) -> bool {
        self.borrow().is_some_and(|inner| inner.is_phrase_typed(cx))
    }

    /// Returns whether the user has confirmed that they want to leave, now that they clicked the button for that.
    ///
    /// The first click of a double click might be what made us ask, so its second click mustn't count as confirming it.
    pub fn is_confirmed_by_click(&self, cx: &Cx) -> bool {
        self.borrow().is_some_and(|inner| {
            inner.is_phrase_typed(cx) && inner.confirmation_start.is_some_and(|start| start.elapsed() > DOUBLE_CLICK_TIMEOUT)
        })
    }

    /// Returns whether the user changed what they've typed so far.
    pub fn phrase_changed(&self, cx: &Cx, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.view.text_input(cx, ids!(phrase_input)).changed(actions).is_some())
    }

    /// Returns whether the user pressed Return after typing the phrase.
    pub fn phrase_returned(&self, cx: &Cx, actions: &Actions) -> bool {
        self.borrow().is_some_and(|inner| inner.view.text_input(cx, ids!(phrase_input)).returned(actions).is_some())
    }
}

/// Returns the headline and details of the warning about leaving a room or space, along with the given rooms within it.
///
/// The user must have a higher role than [`OwnRole::Member`] in at least one of them.
fn warning_text(impact: LeaveImpact, is_space: bool, rooms_within: &[(RoomNameId, LeaveImpact)]) -> (String, String) {
    let noun = if is_space { "space" } else { "room" };
    // Describes the rooms within this space in which the user has the given role or a higher one, if any.
    let rooms_with = |role: OwnRole| {
        let rooms: Vec<_> = rooms_within.iter().filter(|(_, impact)| impact.own_role >= role).collect();
        match (rooms.len(), rooms.iter().all(|(name, _)| name.is_space())) {
            (0, _) => None,
            (1, true) => Some("a subspace"),
            (1, false) => Some("a room"),
            (_, true) => Some("subspaces"),
            (_, false) => Some("rooms"),
        }
    };

    let headline = match (impact.own_role, rooms_with(OwnRole::CoCreator)) {
        (OwnRole::Creator, _) => format!("You created this {noun}!"),
        (OwnRole::CoCreator, _) => format!("You're a creator of this {noun}!"),
        // A warning about the rooms that the user created matters more than their role in the space.
        (_, Some(rooms)) => format!("You're also leaving {rooms} that you created!"),
        (OwnRole::Admin, _) if impact.who_stays == WhoStays::NoAdmins => "You're the only admin.".to_string(),
        (OwnRole::Admin, _) => format!("You're an admin of this {noun}."),
        (OwnRole::Moderator, _) => format!("You're a moderator of this {noun}."),
        (OwnRole::Member, _) => format!(
            "You're also leaving {} that you help run.",
            rooms_with(OwnRole::Moderator).unwrap_or("rooms"),
        ),
    };

    // If the headline is about rooms within the space, "it" wouldn't be clear.
    let it = if impact.own_role < OwnRole::CoCreator && rooms_with(OwnRole::CoCreator).is_some() {
        format!("this {noun}")
    } else {
        "it".to_string()
    };
    let own_details = match (impact.who_stays, impact.own_role) {
        (_, OwnRole::Member) => None,
        (WhoStays::Nobody, _) => Some(format!("You're alone in {it}. Nobody can ever re-join it, not even you.")),
        (WhoStays::NoAdmins, _) => Some(format!("Nobody else can manage {it}.")),
        (WhoStays::Admins, OwnRole::Moderator) => Some(format!("Others will have to moderate {it}.")),
        (WhoStays::Admins, _) => Some(format!("Others will have to manage {it}.")),
    };
    let list_rooms = |is_listed: &dyn Fn(LeaveImpact) -> bool| {
        let names: Vec<_> = rooms_within.iter()
            .filter(|(_, impact)| is_listed(*impact))
            .map(|(name, _)| format!("\"{name}\""))
            .collect();
        (!names.is_empty()).then(|| human_readable_list(&names, MAX_LISTED_ROOMS))
    };
    let details: Vec<String> = [
        own_details,
        list_rooms(&|impact| impact.own_role == OwnRole::Creator).map(|rooms| format!("You created {rooms}.")),
        list_rooms(&|impact| impact.own_role == OwnRole::CoCreator).map(|rooms| format!("You're a creator of {rooms}.")),
        list_rooms(&|impact| impact.own_role == OwnRole::Admin).map(|rooms| format!("You're an admin of {rooms}.")),
        list_rooms(&|impact| impact.own_role == OwnRole::Moderator).map(|rooms| format!("You're a moderator of {rooms}.")),
        list_rooms(&|impact| impact.who_stays == WhoStays::NoAdmins)
            .map(|rooms| format!("Nobody else can manage {rooms}.")),
        list_rooms(&|impact| impact.who_stays == WhoStays::Nobody)
            .map(|rooms| format!("You're alone in {rooms}. Nobody can ever re-join, not even you.")),
    ].into_iter().flatten().collect();

    (headline, details.join("\n"))
}

/// Returns only the letters of the given text in lowercase,
/// so that it doesn't matter how the user typed any spaces, quotes, or capital letters.
fn lowercase_letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect()
}
