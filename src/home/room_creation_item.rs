//! A `RoomCreationItem` shows the room's creation event at the very beginning of its timeline.
//!
//! Above that event (and the rest of the room's setup, if it's grouped with it), it shows the room's avatar, name,
//! topic and settings so it's obvious you've reached the top, plus a link to the older room that it replaced, if any.

use std::sync::Arc;
use imbl::Vector;
use makepad_widgets::*;
use matrix_sdk::ruma::{OwnedRoomId, events::StateEventContentChange};
use matrix_sdk_ui::timeline::{AnyOtherStateEventContentChange, EventTimelineItem, TimelineItem, TimelineItemContent};

use crate::{
    app::AppStateAction,
    home::{
        room_read_receipt::populate_read_receipts,
        room_screen::ItemDrawnStatus,
        rooms_list::RoomAvatarUpdated,
        new_message_context_menu::MessageDetails,
        small_state_event::{populate_group_summary, populate_small_state_event_widget},
        state_event_group::{SmallStateEventWidgetRefExt, StateEventGroup, StateEventGroupHeaderWidgetRefExt},
        timeline_items::{ChangedItems, SmallStateContent, TimelineInfo, is_room_create, items_in},
    },
    room::{PredecessorRoomDetails, room_badges::RoomSettings, room_info::get_rooms_list_avatar, room_topic::RoomTopic},
    shared::{avatar::AvatarWidgetExt, collapsible_html::CollapsibleHtmlWidgetExt},
    utils::RoomNameId,
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    // A card with a room's avatar, name, alias, topic and settings, shown at the very beginning of its timeline.
    mod.widgets.RoomIntroCard = set_type_default() do #(RoomIntroCard::register_widget(vm)) {
        ..mod.widgets.RoundedView
        width: Fill, height: Fit
        flow: Down
        align: Align{x: 0.5}
        margin: Inset{top: 10, bottom: 6, left: 10, right: 10}
        padding: Inset{top: 18, bottom: 18, left: 16, right: 16}
        max_side_padding: "5vw"
        spacing: 6
        show_bg: true
        draw_bg +: {
            color: (COLOR_SECONDARY)
            border_radius: 8.0
        }

        room_avatar := Avatar {
            width: 48, height: 48
            margin: Inset{bottom: 4}
            cursor: MouseCursor.Default
            text_view +: {
                text +: {
                    draw_text +: { text_style: TITLE_TEXT {font_size: 16} }
                }
            }
        }

        room_name := Label {
            width: Fill, height: Fit
            flow: Flow.Right{wrap: true}
            align: Align{x: 0.5}
            draw_text +: {
                text_style: TITLE_TEXT {font_size: 14}
                color: (ROOM_NAME_TEXT_COLOR)
            }
            text: ""
        }

        room_alias := Label {
            visible: false
            width: Fill, height: Fit
            flow: Flow.Right{wrap: true}
            align: Align{x: 0.5}
            margin: Inset{top: -4}
            draw_text +: {
                text_style: TITLE_TEXT {font_size: 10}
                color: (COLOR_TEXT_FAINT)
            }
            text: ""
        }

        room_topic := CollapsibleHtml {
            visible: false
            collapsed_lines: 3
            limits_line_width: true
            align: Align{x: 0.5, y: 0}
            html +: {
                align: Align{x: 0.5, y: 0.5}
                font_size: 10.5
                font_color: (MESSAGE_TEXT_COLOR)
            }
        }

        description := Label {
            width: Fill, height: Fit
            flow: Flow.Right{wrap: true}
            align: Align{x: 0.5}
            draw_text +: {
                text_style: REGULAR_TEXT {font_size: 10}
                color: (COLOR_TEXT_SUBTLE)
            }
            text: "This is the beginning of the room."
        }

        older_room_button := mod.widgets.OlderRoomButton {
            visible: false
            margin: Inset{bottom: 6}
            // Only a tap opens the older room, not a press that scrolls the timeline it's in.
            enable_long_press: true
            reset_hover_on_click: true
        }

        badges := mod.widgets.RoomCardBadges {
            align: Align{x: 0.5}
            margin: Inset{top: 6}
        }
    }

    mod.widgets.RoomCreationItem = #(RoomCreationItem::register_widget(vm)) {
        width: Fill,
        height: Fit,
        flow: Down,

        intro := mod.widgets.RoomIntroCard {}

        header := mod.widgets.StateEventGroupHeader {}

        first_event := mod.widgets.SmallStateEvent {
            visible: false
            margin: Inset{ top: 0.0, bottom: 4.0 }
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct RoomIntroCard {
    #[deref] view: View,
}

impl Widget for RoomIntroCard {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl RoomIntroCardRef {
    /// Shows the given alias, topic and settings of a room, hiding the alias and topic if they're `None`.
    pub fn show_details(&self, cx: &mut Cx, alias: Option<&str>, topic: Option<&RoomTopic>, settings: &RoomSettings) {
        let Some(inner) = self.borrow() else { return };
        let room_alias = inner.view.label(cx, ids!(room_alias));
        room_alias.set_text(cx, alias.unwrap_or_default());
        room_alias.set_visible(cx, alias.is_some());
        inner.view.collapsible_html(cx, ids!(room_topic)).show_topic(cx, topic);

        settings.show(cx, &inner.view.widget(cx, ids!(badges)));
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct RoomCreationItem {
    #[deref] view: View,
    #[rust] room_name_id: Option<RoomNameId>,
    #[rust] predecessor_room: Option<PredecessorRoomDetails>,
}

impl Widget for RoomCreationItem {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if let Event::Actions(actions) = event {
            if self.view.button(cx, ids!(older_room_button)).clicked(actions)
                && let Some(predecessor_room) = self.predecessor_room.clone()
            {
                cx.action(AppStateAction::NavigateToRoom {
                    room_to_close: None,
                    destination_room: predecessor_room.into(),
                    thread_root_event_id: None,
                });
            }
            for action in actions {
                if let Some(AppStateAction::RoomNameUpdated(new_room_name)) = action.downcast_ref()
                    && self.is_showing_room(new_room_name.room_id())
                {
                    self.room_name_id = Some(new_room_name.clone());
                    self.show_room(cx);
                }
                if let Some(RoomAvatarUpdated { room_id }) = action.downcast_ref()
                    && self.is_showing_room(room_id)
                {
                    self.show_room(cx);
                }
            }
        }
        self.view.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

impl RoomCreationItem {
    fn is_showing_room(&self, room_id: &OwnedRoomId) -> bool {
        self.room_name_id.as_ref().is_some_and(|r| r.room_id() == room_id)
    }

    /// Shows the given room's name, avatar and settings, plus a link to the older room that it replaced, if any.
    ///
    /// The settings come from the room's state events in `items`, which are all loaded once its creation event is.
    fn set_room(
        &mut self,
        cx: &mut Cx,
        room_name_id: Option<&RoomNameId>,
        items: &Vector<Arc<TimelineItem>>,
        create_event: &EventTimelineItem,
        create_event_content: &SmallStateContent,
    ) {
        use AnyOtherStateEventContentChange as C;
        use StateEventContentChange::Original;

        let create_content = if let SmallStateContent::OtherState(other) = create_event_content
            && let C::RoomCreate(Original { content, .. }) = other.content()
        {
            Some(content)
        } else {
            None
        };
        self.room_name_id = room_name_id.cloned();
        self.predecessor_room = create_content
            .and_then(|content| content.predecessor.as_ref())
            .map(|predecessor| PredecessorRoomDetails::new(
                predecessor.room_id.clone(),
                room_name_id.map(|room_name_id| room_name_id.display_name().clone()),
                Some(create_event.sender()),
            ));
        self.view.label(cx, ids!(description)).set_text(cx, match self.predecessor_room {
            Some(_) => "This room is a continuation of an older room.",
            None => "This is the beginning of the room.",
        });
        self.view.button(cx, ids!(older_room_button)).set_visible(cx, self.predecessor_room.is_some());

        // Each setting's latest value is the one that's in effect.
        let (mut join_rule, mut history_visibility, mut guest_access) = (None, None, None);
        let (mut topic, mut alias, mut only_some_can_send) = (None, None, None);
        let mut is_encrypted = false;
        for event in items.iter().rev().filter_map(|item| item.as_event()) {
            let TimelineItemContent::OtherState(other) = event.content() else { continue };
            match other.content() {
                C::RoomJoinRules(Original { content, .. }) => { join_rule.get_or_insert(&content.join_rule); }
                C::RoomHistoryVisibility(Original { content, .. }) => { history_visibility.get_or_insert(&content.history_visibility); }
                C::RoomGuestAccess(Original { content, .. }) => { guest_access.get_or_insert(&content.guest_access); }
                C::RoomTopic(Original { content, .. }) => { topic.get_or_insert(content); }
                C::RoomCanonicalAlias(Original { content, .. }) => { alias.get_or_insert(content.alias.as_ref().or(content.alt_aliases.first())); }
                C::RoomPowerLevels(Original { content, .. }) => { only_some_can_send.get_or_insert(content.events_default > content.users_default); }
                // Encryption can't be turned off once it's on.
                C::RoomEncryption(_) => is_encrypted = true,
                _ => {}
            }
        }

        self.view.room_intro_card(cx, ids!(intro)).show_details(
            cx,
            alias.flatten().map(|alias| alias.as_str()),
            topic.and_then(RoomTopic::from_content).as_ref(),
            &RoomSettings {
                is_encrypted: Some(is_encrypted),
                join_rule: join_rule.cloned(),
                history_visibility: history_visibility.cloned(),
                guest_access: guest_access.cloned(),
                is_posting_limited: only_some_can_send == Some(true),
                is_in_room_directory: false,
                local_only_server: create_content
                    .filter(|content| !content.federate)
                    .map(|_| create_event.sender().server_name().to_owned()),
                room_version: create_content.map(|content| content.room_version.clone()),
            },
        );
        self.show_room(cx);
    }

    fn show_room(&mut self, cx: &mut Cx) {
        let Some(room_name_id) = self.room_name_id.as_ref() else { return };
        let room_avatar = get_rooms_list_avatar(cx, room_name_id);
        self.view.avatar(cx, ids!(room_avatar)).show_room(cx, &room_avatar, None);
        let name = room_name_id.display();
        let room_name = self.view.label(cx, ids!(room_name));
        room_name.set_text(cx, &name);
        room_name.set_visible(cx, !room_name_id.is_empty());
        // A room without a name already shows its alias as its name.
        let room_alias = self.view.label(cx, ids!(room_alias));
        let alias = room_alias.text();
        room_alias.set_visible(cx, !alias.is_empty() && alias != name);
    }
}

/// Creates, populates, and adds the room's creation item at `item_id`, for the room's creation event.
///
/// If `group` is `Some`, it's the room's setup, which this item sums up just like a group's summary item does.
pub(super) fn populate_room_creation_item(
    cx: &mut Cx,
    list: &mut PortalList,
    item_id: usize,
    timeline: TimelineInfo,
    group: Option<&StateEventGroup>,
    create_event: &EventTimelineItem,
    create_event_content: &SmallStateContent,
    create_event_details: MessageDetails,
    room_name_id: Option<&RoomNameId>,
    item_drawn_status: ItemDrawnStatus,
) -> (WidgetRef, ItemDrawnStatus) {
    let (item, existed) = list.item_with_existed(cx, item_id, id!(RoomCreationItem));
    if !(existed && item_drawn_status.content_drawn)
        && let Some(mut inner) = item.as_room_creation_item().borrow_mut()
    {
        inner.set_room(cx, room_name_id, timeline.items, create_event, create_event_content);
    }
    item.state_event_group_header(cx, ids!(header)).set_shown(group.is_some());
    if let Some(group) = group {
        return populate_group_summary(cx, item, existed, timeline, group, create_event, Some(create_event_content), create_event_details, item_drawn_status);
    }
    let first_event = item.small_state_event(cx, ids!(first_event));
    first_event.set_details(cx, create_event_details);
    let first_event_was_shown = existed && first_event.visible();
    first_event.set_shown(true);
    populate_read_receipts(&first_event, cx, timeline.kind, create_event);
    let (_, first_event_status) = populate_small_state_event_widget(
        cx,
        (*first_event).clone(),
        first_event_was_shown,
        timeline.kind,
        create_event,
        create_event_content,
        item_drawn_status,
        false,
    );
    (item, first_event_status)
}

/// Returns the index of the room's creation item if the given changes added or changed a setting that it shows.
pub(super) fn get_creation_item_to_redraw(items: &Vector<Arc<TimelineItem>>, changes: &[ChangedItems]) -> Option<usize> {
    use AnyOtherStateEventContentChange as C;
    let changed_settings = changes.iter()
        .flat_map(|change| items_in(items, &change.new))
        .filter_map(|item| item.as_event())
        .any(|event| matches!(event.content(), TimelineItemContent::OtherState(other) if matches!(other.content(),
            C::RoomJoinRules(_) | C::RoomHistoryVisibility(_) | C::RoomGuestAccess(_) | C::RoomTopic(_)
                | C::RoomCanonicalAlias(_) | C::RoomPowerLevels(_) | C::RoomEncryption(_)
        )));
    if !changed_settings {
        return None;
    }
    // The creation event is always the room's very first event.
    let (index, first_event) = items.iter().enumerate().find_map(|(index, item)| Some((index, item.as_event()?)))?;
    matches!(first_event.content(), TimelineItemContent::OtherState(other) if is_room_create(other)).then_some(index)
}
