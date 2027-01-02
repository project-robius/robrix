use crate::home::room_screen::RoomScreenTooltipActions;
use crate::profile::user_profile_cache;
use crate::shared::{emoji_catalog::{get_emoji_catalog, get_shortcode}, inline_image::{InlineImageRef, InlineImageWidgetRefExt}, popup_list::{PopupKind, enqueue_popup_notification}, recent_emojis::record_emoji_pick};
use crate::sliding_sync::{current_user_id, submit_async_request, MatrixRequest, TimelineKind};
use indexmap::IndexMap;
use makepad_widgets::*;
use crate::{LivePtr, utils, widget_ref_from_live_ptr};
use matrix_sdk::ruma::{MxcUri, OwnedRoomId, OwnedUserId};
use matrix_sdk_ui::timeline::{ReactionInfo, ReactionsByKeyBySender, TimelineEventItemId};
use unicode_segmentation::UnicodeSegmentation;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    let ReactionLabel = Label {
        padding: 0
        draw_text +: {
            text_style: REGULAR_TEXT {font_size: 10},
            color: (mod.widgets.COLOR_TEXT_BODY)
        }
    }

    mod.widgets.ReactionList = #(ReactionList::register_widget(vm)) {
        width: Fill,
        height: Fit,
        flow: Flow.Right{wrap: true},
        spacing: 6
        margin: Inset{top: 5.0}
        item: View {
            width: Fit,
            // A fixed height, so emoji-only reactions (one point larger) aren't taller than text ones.
            height: 28,
            padding: Inset{left: 6, right: 6},
            // No margins on the sides, because we want the first reaction to be flush with the left edge
            // of the message text, or the last one with the right edge of a message on the right side.
            margin: Inset{ top: 3, bottom: 3 },
            flow: Right,
            align: Align{y: 0.5},
            spacing: 6,

            show_bg: true
            draw_bg +: {
                // Anything that we apply over must be an `instance`.
                reaction_bg_color: instance(mod.widgets.COLOR_REACTION_BG)
                reaction_border_color: instance(mod.widgets.COLOR_REACTION_BORDER)
                color_hover: uniform((mod.widgets.COLOR_REACTION_HOVER_TINT))
                hover: instance(0.0)
                border_size: uniform(1.5)
                border_radius: uniform(3.0)

                get_color: fn() -> vec4 {
                    return mix(self.reaction_bg_color, mix(self.reaction_bg_color, self.color_hover, 0.2), self.hover)
                }

                pixel: fn() {
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                    sdf.box(
                        self.border_size,
                        self.border_size,
                        self.rect_size.x - self.border_size * 2.0,
                        self.rect_size.y - self.border_size * 2.0,
                        max(1.0, self.border_radius)
                    )
                    sdf.fill_keep(self.get_color())
                    if self.border_size > 0.0 {
                        sdf.stroke(self.reaction_border_color, self.border_size)
                    }
                    return sdf.result;
                }
            }

            animator: Animator{
                hover: {
                    default: @off
                    off: AnimatorState{
                        from: {all: Snap}
                        apply: { draw_bg: {hover: 0.0} }
                    }
                    on: AnimatorState{
                        from: {all: Snap}
                        apply: { draw_bg: {hover: 1.0} }
                    }
                }
            }

            custom_emoji := mod.widgets.InlineImage { width: 18, height: 18 }
            reaction := ReactionLabel {
                flow: Flow.Right { wrap: false },
                // Not the whole line, since the count after it needs some room too.
                width: Fit{max: FitBound.Rel{base: Base.Line, factor: 0.9}},
                max_lines: 1,
                text_overflow: Ellipsis,
            }
            count := ReactionLabel {}
        }
    }

}
/// How much room a reaction needs besides its text and its count: the padding and spacing of its button.
const WIDTH_BESIDE_TEXT: f64 = 18.0;
/// The width of each digit of a reaction's count.
const DIGIT_WIDTH: f64 = 8.0;

#[derive(Clone, Debug)]
pub struct ReactionData {
    /// Original reaction string from the backend before emoji shortcode conversion.
    pub reaction: String,
    /// Boolean indicating if the current user is also a sender of this reaction.
    pub includes_user: bool,
    /// List of all users who have reacted to the emoji.
    pub reaction_senders: IndexMap<OwnedUserId, ReactionInfo>,
    /// The ID of the room that the reaction is for
    pub room_id: OwnedRoomId,
}

impl ReactionData {
    /// Returns this reaction with each emoji's shortcode in parentheses after it, e.g., "👍 (+1)".
    ///
    /// A run of the same emoji only gets one shortcode, after its last emoji.
    /// A custom emoji is just its `:shortcode:`, or "a custom emoji" if no sender named it.
    pub fn format_with_shortcodes(&self) -> String {
        if is_custom_emoji(&self.reaction) {
            return self.reaction_senders.values()
                .find_map(|info| info.shortcode.as_deref())
                .map_or_else(
                    || "a custom emoji".into(),
                    |shortcode| format!(":{}:", shortcode.trim_matches(':')),
                );
        }
        let mut text = String::new();
        let mut graphemes = self.reaction.graphemes(true).peekable();
        while let Some(grapheme) = graphemes.next() {
            text.push_str(grapheme);
            let Some(emoji) = emojis::get(grapheme) else { continue };
            let next_emoji = graphemes.peek().and_then(|next| emojis::get(next));
            if next_emoji != Some(emoji)
                && let Some(shortcode) = get_shortcode(emoji)
            {
                text.push_str(&format!(" ({shortcode})"));
                if next_emoji.is_some() {
                    text.push(' ');
                }
            }
        }
        text
    }
}

#[derive(Script, Widget)]
pub struct ReactionList {
    #[uid] uid: WidgetUid,
    #[redraw] #[rust] area: Area,
    #[live] item: Option<LivePtr>,
    #[rust] children: Vec<(ViewRef, ReactionData)>,
    /// The custom emoji in our buttons, which need our events so they can load and animate,
    /// and the label that shows each one's name if we can't show its image.
    #[rust] custom_emoji_images: Vec<(InlineImageRef, LabelRef)>,
    /// The labels in our buttons that show a reaction's text, and how much room each one's button needs besides it.
    #[rust] text_labels: Vec<(LabelRef, f64)>,
    #[layout] layout: Layout,
    #[walk] walk: Walk,
    /// Whether we're on the right side, see [`ReactionListRef::set_on_right()`].
    #[rust] is_on_right: bool,

    #[rust] timeline_kind: Option<TimelineKind>,
    #[rust] timeline_event_id: Option<TimelineEventItemId>,
    /// Whether the user can react in this room, in which case clicking a reaction toggles it.
    #[rust] is_reacting_allowed: bool,

    /// A cheap hash of the last reaction list populuated in this widget.
    /// Consists of: `(reaction count, total senders, num sent by me, whether others' custom emoji are shown)`.
    #[rust] last_reaction_counts: Option<(usize, usize, usize, bool)>,
}

impl ScriptHook for ReactionList {
    fn on_after_reload(&mut self, _vm: &mut ScriptVm) {
        // A reload never reaches the buttons we built from the template,
        // so we forget the last counts to make the next `set_list()` rebuild them.
        self.last_reaction_counts = None;
    }
}

impl Widget for ReactionList {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.children.is_empty() {
            self.area = Area::Empty;
            return DrawStep::done();
        }
        for (custom_emoji, name_label) in &self.custom_emoji_images {
            let can_show_image = custom_emoji.load_image(cx);
            name_label.set_visible(cx, !can_show_image);
        }
        cx.begin_turtle(walk, self.layout);
        // On the right side, the reactions wrap at our maximum width, and then we're only as wide as the widest row.
        let max_width = if self.is_on_right { cx.current_turtle_max_width() } else { None };
        if let Some(max_width) = max_width {
            cx.turtle_mut().set_width(max_width);
        }
        let row_width = max_width.unwrap_or_else(|| cx.turtle().inner_width());
        for (label, width_beside_text) in &self.text_labels {
            if let Some(mut label) = label.borrow_mut() {
                label.walk.max_width = Some(FitBound::Abs(row_width - width_beside_text));
            }
        }
        let mut drawn_ranges = Vec::with_capacity(self.children.len());
        for (button, _) in self.children.iter_mut() {
            let start = cx.align_list_len();
            let _ = button.draw(cx, scope);
            drawn_ranges.push(TurtleAlignRange { start, end: cx.align_list_len() });
        }
        if max_width.is_some() {
            self.reverse_rows(cx, &drawn_ranges);
            cx.turtle_mut().set_width(f64::NAN);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        for (custom_emoji, _) in &self.custom_emoji_images {
            custom_emoji.handle_event(cx, event, scope);
        }
        for (button_ref, reaction_data) in self.children.iter() {
            let button_area = button_ref.area();
            // Note: the `break` statements are used to break out of the loop over
            // all reaction buttons, since a hit event can only occur on one button.
            match event.hits(cx, button_area) {
                Hit::FingerDown(fde) => {
                    if !fde.device.is_touch() {
                        cx.set_key_focus(button_area);
                    }
                    break;
                }
                Hit::FingerHoverIn(..) => {
                    self.do_hover_in(cx, scope, button_ref, reaction_data.clone());
                    break;
                }
                Hit::FingerHoverOut(_) => {
                    self.do_hover_out(cx, scope, button_ref);
                    break;
                }
                // A long press is treated as a hover-in.
                Hit::FingerLongPress(_) => {
                    utils::long_press_feedback(cx);
                    self.do_hover_in(cx, scope, button_ref, reaction_data.clone());
                    break;
                }
                Hit::FingerUp(fue) => {
                    // If the finger is not over the button, treat it as a hover-out.
                    if !fue.is_over {
                        self.do_hover_out(cx, scope, button_ref);
                    }
                    // Otherwise, a primary click/press over the button should toggle the reaction.
                    else if fue.is_primary_hit() && fue.was_tap() {
                        if !self.is_reacting_allowed {
                            enqueue_popup_notification(REACTING_NOT_ALLOWED, PopupKind::Warning, Some(4.0));
                            break;
                        }
                        let Some(kind) = &self.timeline_kind else { return };
                        let Some(timeline_event_id) = &self.timeline_event_id else {
                            return;
                        };
                        submit_async_request(MatrixRequest::ToggleReaction {
                            timeline_kind: kind.clone(),
                            timeline_event_id: timeline_event_id.clone(),
                            reaction: reaction_data.reaction.clone(),
                        });
                        // update the reaction button before the timeline is updated
                        let mut reaction_button = button_ref.clone();
                        apply_reaction_button_colors(cx, &mut reaction_button, !reaction_data.includes_user);
                        // If that fails before the next draw, the reactions are the same as before,
                        // and `set_list()` still has to give this button its old colors back.
                        self.last_reaction_counts = None;
                        self.do_hover_out(cx, scope, button_ref);
                    }
                    // Touch never sends a hover-out, so clear the highlight the long press set.
                    else if fue.has_long_press_occurred {
                        button_ref.animator_cut(cx, ids!(hover.off));
                    }
                    break;
                }
                Hit::FingerScroll(_) => {
                    self.do_hover_out(cx, scope, button_ref);
                    break;
                }
                _ => {}
            }
        }
    }
}

impl ReactionList {
    /// Reverses the order of the reactions within each row, so that a new one doesn't move those before it
    /// on the right side. `drawn_ranges` is what was drawn for each reaction.
    fn reverse_rows(&self, cx: &mut Cx2d, drawn_ranges: &[TurtleAlignRange]) {
        let rects: Vec<Rect> = self.children.iter().map(|(button, _)| button.area().rect(cx)).collect();
        let mut reactions = rects.iter().zip(drawn_ranges).peekable();
        for row in rects.chunk_by(|a, b| a.pos.y == b.pos.y) {
            let row_left = row[0].pos.x;
            let row_right = row[row.len() - 1].pos.x + row[row.len() - 1].size.x;
            for (rect, range) in reactions.by_ref().take(row.len()) {
                let new_x = row_left + row_right - rect.pos.x - rect.size.x;
                cx.shift_align_range(range, dvec2(new_x - rect.pos.x, 0.0));
            }
        }
    }

    /// Deals with to any event/hit that triggers a hover-in action.
    fn do_hover_in(
        &self,
        cx: &mut Cx,
        _scope: &mut Scope,
        button_ref: &ViewRef,
        reaction_data: ReactionData,
    ) {
        cx.widget_action(
            self.widget_uid(), 
            RoomScreenTooltipActions::HoverInReactionButton {
                widget_rect: button_ref.area().rect(cx),
                reaction_data,
            },
        );
        button_ref.animator_cut(cx, ids!(hover.on));
        cx.set_cursor(MouseCursor::Hand);
    }

    /// Deals with to any event/hit that triggers a hover-out action.
    fn do_hover_out(
        &self,
        cx: &mut Cx,
        _scope: &mut Scope,
        button_ref: &ViewRef,
    ) {
        cx.widget_action(self.widget_uid(),  RoomScreenTooltipActions::HoverOut);
        button_ref.animator_cut(cx, ids!(hover.off));
        cx.set_cursor(MouseCursor::Default);
    }
}


impl ReactionListRef {
    /// Moves the reactions to the right side, where we're only as wide as they are, or back to the left.
    pub fn set_on_right(&self, is_on_right: bool) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.is_on_right = is_on_right;
        inner.layout.align.x = if is_on_right { 1.0 } else { 0.0 };
        inner.walk.width = if is_on_right {
            Size::Fit { min: None, max: Some(FitBound::Rel { base: Base::Unused, factor: 1.0 }) }
        } else {
            Size::fill()
        };
    }

    /// Returns how many reactions there are to show.
    pub fn len(&self) -> usize {
        self.borrow().map_or(0, |inner| inner.children.len())
    }

    /// Returns whether there are no reactions to show.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Set the list of reactions and their counts to display in the ReactionList widget,
    /// along with the room ID and event ID that these reactions are for.
    ///
    /// This will clear any existing list of reactions and replace it with the given one.
    ///
    /// The given `event_tl_item_reactions` is a map from each reaction's raw string (including any variant selectors)
    /// to the list of users who have reacted with that reaction.
    ///
    /// The given `room_id` is the ID of the room that these reactions are for.
    ///
    /// The given `timeline_event_item_id` is the ID of the event that these reactions are for.
    /// Required by Matrix API
    ///
    /// If `is_reacting_allowed` is false, clicking a reaction won't toggle it.
    ///
    /// If `should_show_others_media` is false, the custom emoji that only others reacted with
    /// just show their `:shortcode:`, and we don't fetch their images.
    pub fn set_list(
        &mut self,
        cx: &mut Cx,
        event_tl_item_reactions: Option<&ReactionsByKeyBySender>,
        timeline_kind: &TimelineKind,
        timeline_event_item_id: &TimelineEventItemId,
        _id: usize,
        is_reacting_allowed: bool,
        should_show_others_media: bool,
    ) {
        let Some(mut inner) = self.borrow_mut() else { return };
        inner.is_reacting_allowed = is_reacting_allowed;
        let Some(curr_user_id) = current_user_id() else { return };
        let Some(event_tl_item_reactions) = event_tl_item_reactions else {
            inner.children.clear();
            inner.custom_emoji_images.clear();
            inner.text_labels.clear();
            inner.last_reaction_counts = None;
            return;
        };

        // try to see if we can skip populating/redrawing if nothing's changed.
        let mut total_senders = 0;
        let mut num_sent_by_me = 0;
        for (_, reaction_senders) in event_tl_item_reactions.iter() {
            total_senders += reaction_senders.len();
            num_sent_by_me += reaction_senders.contains_key(&curr_user_id) as usize;
        }
        let new_counts = (event_tl_item_reactions.len(), total_senders, num_sent_by_me, should_show_others_media);
        if inner.last_reaction_counts == Some(new_counts)
            && inner.timeline_event_id.as_ref() == Some(timeline_event_item_id)
        {
            return;
        }
        // here, things have changed, so we need to repopulate the list of reactions and redraw it.
        inner.last_reaction_counts = Some(new_counts);
        inner.children.clear();
        inner.custom_emoji_images.clear();
        inner.text_labels.clear();
        for (reaction_text, reaction_senders) in event_tl_item_reactions.iter() {
            let mut includes_user: bool = false;
            for (sender, _) in reaction_senders.iter() {
                if sender == &curr_user_id {
                    includes_user = true;
                }
                // Pre-fetch the profile of each reaction sender into the cache for future use in the tooltip.
                // TODO: we shouldn't do this, it's wasteful. Instead, fetch it on demand
                //       when showing the tooltip; we just need to add a way to update a live tooltip.
                //       And now that we have room member lists, we can just use that (especially once
                //       we convert them to a hashmap in the async backend, in the future)
                let _ = user_profile_cache::with_user_profile(
                    cx,
                    sender.clone(),
                    Some(timeline_kind.room_id()),
                    true, |_, _| { },
                );
            }

            let reaction_data = ReactionData {
                reaction: reaction_text.to_string(),
                includes_user,
                reaction_senders: reaction_senders.clone(),
                room_id: timeline_kind.room_id().clone(),
            };
            let mut button = widget_ref_from_live_ptr(cx, inner.item).as_view();
            let reaction_label = button.label(cx, ids!(reaction));
            if is_custom_emoji(reaction_text) {
                reaction_label.set_text(cx, &reaction_data.format_with_shortcodes());
                if includes_user || should_show_others_media {
                    let custom_emoji = button.inline_image(cx, ids!(custom_emoji));
                    custom_emoji.set_mxc_uri(reaction_text.as_str().into());
                    inner.custom_emoji_images.push((custom_emoji, reaction_label));
                }
            } else {
                reaction_label.set_text(cx, &reaction_data.reaction);
                let is_emoji_only = reaction_text.graphemes(true).all(|g| emojis::get(g).is_some());
                if is_emoji_only && let Some(mut label) = reaction_label.borrow_mut() {
                    label.draw_text.text_style.font_size += 1.0;
                }
            }
            let count = reaction_senders.len().to_string();
            inner.text_labels.push((button.label(cx, ids!(reaction)), WIDTH_BESIDE_TEXT + DIGIT_WIDTH * count.len() as f64));
            button.label(cx, ids!(count)).set_text(cx, &count);
            apply_reaction_button_colors(cx, &mut button, reaction_data.includes_user);
            inner.children.push((button, reaction_data));
        }
        inner.timeline_kind = Some(timeline_kind.clone());
        inner.timeline_event_id = Some(timeline_event_item_id.clone());
    }

    pub fn get_own_reactions(&self) -> Vec<String> {
        self.borrow().map(|inner| inner.children.iter()
            .filter(|(_, reaction_data)| reaction_data.includes_user)
            .map(|(_, reaction_data)| reaction_data.reaction.clone())
            .collect()
        ).unwrap_or_default()
    }

    /// Returns where the button for the user's own `reaction` was in the last draw,
    /// or `None` if this list doesn't show that the user sent it.
    pub fn own_reaction_rect(&self, cx: &Cx, reaction: &str) -> Option<Rect> {
        let inner = self.borrow()?;
        let (button, _) = inner.children.iter()
            .find(|(_, reaction_data)| reaction_data.includes_user && reaction_data.reaction == reaction)?;
        // A button that wasn't drawn has no rect.
        Some(button.area().rect(cx)).filter(|rect| rect.size.y > 0.0)
    }

    /// Returns where each of the reaction buttons was in the last draw.
    pub fn button_rects(&self, cx: &Cx) -> Vec<Rect> {
        self.borrow().map_or_else(Vec::new, |inner| inner.children.iter().map(|(button, _)| button.area().rect(cx)).collect())
    }

    /// Returns `true` if the `abs` coord is within one of the reaction buttons.
    pub fn contains_button(&self, cx: &Cx, abs: DVec2) -> bool {
        let Some(inner) = self.borrow() else { return false };
        inner.children.iter().any(|(button, _)|
            button.area().clipped_rect(cx).contains(abs)
        )
    }

    /// Returns any `RoomScreenTooltipActions` that occurred in the given list of `actions`.
    ///
    /// This function checks if there is a widget action associated with the current
    /// widget's unique identifier in the provided `actions`.
    /// If an action exists, it is cast to `RoomScreenTooltipActions` and returned.
    /// Otherwise, it returns `RoomScreenTooltipActions::None`.
    pub fn hovered_in(&self, actions: &Actions) -> RoomScreenTooltipActions {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            item.cast()
        } else {
            RoomScreenTooltipActions::None
        }
    }
    /// Returns whether the given `actions` contained a `RoomScreenTooltipActions::HoverOut` action.
    pub fn hovered_out(&self, actions: &Actions) -> bool {
        if let Some(item) = actions.find_widget_action(self.widget_uid()) {
            matches!(item.cast(), RoomScreenTooltipActions::HoverOut)
        } else {
            false
        }
    }
}

fn apply_reaction_button_colors(cx: &mut Cx, button: &mut ViewRef, includes_user: bool) {
    if includes_user {
        script_apply_eval!(cx, button, {
            draw_bg +: {
                reaction_bg_color: mod.widgets.COLOR_REACTION_BG_INCLUDES_USER,
                reaction_border_color: mod.widgets.COLOR_REACTION_BORDER_INCLUDES_USER,
            }
        });
    } else {
        script_apply_eval!(cx, button, {
            draw_bg +: {
                reaction_bg_color: mod.widgets.COLOR_REACTION_BG,
                reaction_border_color: mod.widgets.COLOR_REACTION_BORDER,
            }
        });
    }
}

/// Returns whether the given reaction is a custom emoji, which is the `mxc://` URI of its image.
pub fn is_custom_emoji(reaction: &str) -> bool {
    <&MxcUri>::from(reaction).is_valid()
}

/// Returns what to call the given reaction in a sentence, as in "Couldn't send your 👍 reaction".
pub fn get_reaction_name(reaction: &str) -> &str {
    if is_custom_emoji(reaction) { "custom emoji" } else { reaction }
}

/// Returns the reaction that the user typed, or `None` if it's blank.
/// An emoji or `:shortcode:` becomes its fully-qualified emoji, so it matches everyone else's reactions.
pub fn get_typed_reaction(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let emoji = emojis::get(text).or_else(|| {
        let shortcode = text.strip_prefix(':')?.strip_suffix(':')?;
        get_emoji_catalog().get_by_shortcode(&shortcode.to_lowercase())
    });
    Some(emoji.map_or(text, |emoji| emoji.as_str()).to_owned())
}

/// Toggles `reaction` on a message: if the user already sent it or an emoji that looks the same (like ❤ for ❤️),
/// we remove those, or else we add it, which counts as a recent pick for an emoji.
///
/// Returns whether this adds the reaction.
pub fn toggle_reaction(
    cx: &mut Cx,
    timeline_kind: &TimelineKind,
    timeline_event_id: &TimelineEventItemId,
    reactions: Option<&ReactionsByKeyBySender>,
    reaction: &str,
) -> bool {
    let emoji = emojis::get(reaction);
    let own_equivalents: Vec<String> = reactions
        .zip(current_user_id())
        .map(|(reactions, user_id)| reactions.iter()
            .filter(|(key, senders)| senders.contains_key(&user_id)
                && (key.as_str() == reaction || (emoji.is_some() && emojis::get(key) == emoji))
            )
            .map(|(key, _)| key.clone())
            .collect()
        )
        .unwrap_or_default();
    let is_adding = own_equivalents.is_empty();
    let toggled = if is_adding {
        if emoji.is_some() {
            record_emoji_pick(cx, reaction);
        }
        vec![reaction.to_owned()]
    } else {
        own_equivalents
    };
    for reaction in toggled {
        submit_async_request(MatrixRequest::ToggleReaction {
            timeline_kind: timeline_kind.clone(),
            timeline_event_id: timeline_event_id.clone(),
            reaction,
        });
    }
    is_adding
}

/// What we tell the user when they try to react in a room where they aren't allowed to.
pub const REACTING_NOT_ALLOWED: &str = "You don't have permission to react in this room.";
