//! An avatar holds either an image thumbnail or a single-character text label.
//!
//! The Avatar view (either text or image) is masked by a circle.
//!
//! By default, an avatar displays the one-character text label.
//! You can use [AvatarRef::set_text] to set the content of that text label,
//! or [AvatarRef::show_image] to display an image instead of the text.
//!
//! An avatar only fetches its image once it gets drawn. If the user chose to hide that kind of avatar,
//! we keep displaying the text label and never fetch the image, unless the user asks to see it.

use std::path::Path;

use makepad_widgets::*;
use matrix_sdk::{ruma::{EventId, OwnedRoomId, OwnedUserId, UserId}};
use matrix_sdk_ui::timeline::{Profile, TimelineDetails};
use ruma::OwnedMxcUri;

use crate::{
    app::SelectedRoom,
    avatar_cache::{self, AvatarCacheEntry},
    home::{rooms_list::RoomsListRef, spaces_bar::SpacesBarRef},
    profile::{user_profile::{ShowUserProfileAction, UserProfile, UserProfileAndRoomId}, user_profile_cache},
    room::RoomAvatar,
    room_preview_cache::{self, CachedRoomPreview},
    settings::app_preferences::AppPreferencesGlobal,
    shared::{lazy_view::LazyViewWidgetExt, popup_list::{PopupKind, enqueue_popup_notification}, styles::set_view_bg_color},
    sliding_sync::{current_user_id, submit_async_request, MatrixRequest, TimelineKind},
    utils,
};

/// How much each avatar drawn by [`draw_stacked_avatars()`] overlaps the one before it.
const STACKED_AVATAR_OVERLAP: f64 = 5.0;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*


    // An avatar view holds either an image thumbnail or a single character of text.
    // By default, the text label is visible, but can be replaced by an image
    // once it is available.
    //
    // The Avatar view (either text or image) is masked by a circle.
    mod.widgets.Avatar = #(Avatar::register_widget(vm)) {
        width: 36.0,
        height: 36.0,
        // centered horizontally and vertically.
        align: Align{ x: 0.5, y: 0.5 }
        // the text_view and img_view are overlaid on top of each other.
        flow: Overlay,

        // TODO: use PageFlip to switch between text and image instead of an overlay.

        // The text view's bg color for each kind of `TextAvatarBgColor`.
        text_bg_color:              (COLOR_AVATAR_BG)
        text_bg_color_accent:       (COLOR_ROBRIX_PURPLE)
        text_bg_color_disabled:     (COLOR_FG_DISABLED)
        text_bg_color_unknown_room: (COLOR_UNKNOWN_ROOM_AVATAR)

        text_view := CircleView {
            visible: true,
            align: Align { x: 0.5, y: 0.5 }
            show_bg: true,
            draw_bg.color: (COLOR_AVATAR_BG)

            text := Label {
                padding: 0,
                margin: 0,
                width: Fit, height: Fit,
                flow: Flow.Right { wrap: false },
                align: Align{ x: 0.5, y: 0.5 }
                draw_text +: {
                    text_style: TITLE_TEXT { font_size: 15. }
                    color: (COLOR_TEXT_ON_ACCENT),
                }
                text: "?"
            }
        }

        img_view := CircleView {
            visible: false,
            // The image masks itself to a circle, so a transparent bg here would just cost a draw call.
            show_bg: false,
            align: Align { x: 0.5, y: 0.5 }
            img := Image {
                fit: ImageFit.CropToFill,
                width: Fill, height: Fill,
                draw_bg +: {
                    pixel: fn() {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                        let c = self.rect_size * 0.5;
                        let r = min(self.rect_size.x, self.rect_size.y) * 0.5;
                        sdf.circle(c.x, c.y, r);
                        sdf.fill_keep(self.get_color());
                        return sdf.result
                    }
                }
            }
        }
    }

    // An avatar that the user can click to show its image, if they chose to hide that kind of avatar.
    mod.widgets.ClickToShowAvatar = mod.widgets.Avatar {
        click_to_show: true
        text_view +: {
            flow: Down
            // Use the empty space beneath the letter, so that what's below it fits into small avatars too.
            spacing: -3
            // Most avatars are too small for the text of a `ShowImageLabel`.
            show_image_label := LazyView {
                // The icon needs a view around it, since it can't be hidden by itself.
                template: View {
                    width: Fit, height: Fit
                    Icon {
                        width: Fit, height: Fit
                        draw_icon +: {
                            svg: (ICON_EYE_OPEN)
                            color: (COLOR_TEXT_ON_ACCENT)
                        }
                        icon_walk: Walk{width: 14, height: 14}
                    }
                }
            }
            // Replaces that label until the image has been fetched.
            loading_spinner := LazyView {
                template: LoadingSpinner {
                    width: 14, height: 14
                    draw_bg +: { color: (COLOR_TEXT_ON_ACCENT) }
                }
            }
        }
    }
}


/// What an [`Avatar`] is currently set to display.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum AvatarDisplayState {
    /// No image was set, so the one-grapheme text label is visible.
    #[default]
    Text,
    /// An image was set but we don't have its data yet, so we show text.
    ///
    /// We only fetch it once this avatar gets drawn, and not at all while it's hidden.
    ImageNotFetched,
    /// An image was fetched but is still being decoded, so we show text until it's ready.
    ImageLoading,
    /// Showing the fully-decoded avatar image.
    Image,
}

/// The background color behind an avatar's text label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAvatarBgColor {
    Default,
    Accent,
    Disabled,
    UnknownRoom,
}

#[derive(Script, Widget)]
pub struct Avatar {
    #[source] source: ScriptObjectRef,
    #[deref] view: View,

    #[live] text_bg_color: Vec4f,
    #[live] text_bg_color_accent: Vec4f,
    #[live] text_bg_color_disabled: Vec4f,
    #[live] text_bg_color_unknown_room: Vec4f,

    /// Whether clicking this avatar shows its image if that's hidden.
    /// This needs the extra views of a `ClickToShowAvatar`.
    #[live] click_to_show: bool,

    /// Information about the user profile being shown in this Avatar.
    /// If `Some`, this Avatar will respond to clicks/taps.
    #[rust] info: Option<UserProfileAndRoomId>,
    #[rust] display_state: AvatarDisplayState,
    /// Whether this avatar is the one of an invite's room or inviter.
    #[rust] is_invite: bool,
    /// The image that this avatar was set to, if it's one that can be hidden.
    #[rust] avatar_image: Option<AvatarImage>,
    /// Whether that image is hidden (see [`Avatar::should_hide_image()`]), as of the last time we checked.
    #[rust] is_image_hidden: bool,
    /// The last hidden image that the user clicked to show.
    #[rust] clicked_image_uri: Option<OwnedMxcUri>,
    #[rust] applied_text_bg_color: Option<TextAvatarBgColor>,
}

impl ScriptHook for Avatar {
    fn on_after_apply(&mut self, vm: &mut ScriptVm, apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        let cx = vm.cx_mut();
        // A reload resets the text view's bg color, so we re-apply the last one we set.
        if apply.is_reload() && let Some(bg_color) = self.applied_text_bg_color {
            self.set_text_bg_color(cx, bg_color);
        }
        // A reapply (like rotation on mobile) resets the default visibility, so we need to set it again.
        if apply.is_script_reapply() {
            self.update_visibility(cx);
        }
    }
}

impl Widget for Avatar {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);

        // Check to see if this image has been loaded/decoded.
        if self.display_state == AvatarDisplayState::ImageLoading {
            if let Event::Actions(actions) = event {
                if actions.iter().any(|a| a.downcast_ref::<AsyncImageLoad>().is_some())
                    && self.image(cx, ids!(img_view.img)).has_content()
                {
                    self.display_state = AvatarDisplayState::Image;
                    self.update_visibility(cx);
                    self.view.redraw(cx);
                }
            }
        }

        if self.click_to_show && self.is_image_hidden {
            if let Hit::FingerUp(fue) = event.hits(cx, self.view.area())
                && fue.is_over && fue.is_primary_hit() && fue.was_tap()
            {
                self.clicked_image_uri = self.avatar_image.as_ref().map(|image| image.uri.clone());
                if let Some(image_uri) = &self.clicked_image_uri {
                    avatar_cache::forget_failed_avatar(cx, image_uri);
                }
                self.update_visibility(cx);
                // This draws our image, which fetches it if needed.
                self.redraw(cx);
                cx.set_cursor(MouseCursor::Default);
            }
            return;
        }

        let Some(info) = self.info.as_ref() else { return };
        let area = self.view.area();
        match event.hits(cx, area) {
            Hit::FingerDown(fde) if !fde.device.is_touch() => {
                cx.set_key_focus(area);
            }
            Hit::FingerUp(fue) if fue.is_over && fue.is_primary_hit() && fue.was_tap() => {
                cx.widget_action(
                    self.widget_uid(),
                    ShowUserProfileAction::ShowUserProfile(info.clone()),
                );
            }
            _ =>()
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self.display_state == AvatarDisplayState::ImageNotFetched && !self.should_hide_image(cx) {
            self.load_image(cx);
        }
        // Most widgets only set their avatars once, so we check here if the user has changed the setting since then.
        if self.is_image_hidden != self.should_hide_image(cx) {
            self.update_visibility(cx);
        }
        self.view.draw_walk(cx, scope, walk)
    }

    fn set_text(&mut self, cx: &mut Cx, v: &str) {
        self.display_state = AvatarDisplayState::Text;
        self.avatar_image = None;
        self.set_text_label(cx, v);
        self.update_visibility(cx);
    }
}

impl Avatar {
    /// Internal function to sets the text label to the first grapheme of `v`.
    ///
    /// Specifically does NOT change the avatar's display state or image/text view visibility.
    fn set_text_label(&mut self, cx: &mut Cx, v: &str) {
        let f = utils::user_name_first_letter(v)
            .unwrap_or("?").to_uppercase();
        self.label(cx, ids!(text_view.text)).set_text(cx, &f);
    }

    /// Returns whether this avatar's image should be hidden, such that its text label is shown instead.
    ///
    /// We never fetch a hidden image.
    fn should_hide_image(&self, cx: &mut Cx) -> bool {
        let Some(image) = self.avatar_image.as_ref() else { return false };
        let prefs = &cx.global::<AppPreferencesGlobal>().0;
        let is_kind_hidden = match image.kind {
            AvatarKind::OwnUser => return false,
            AvatarKind::OtherUser => prefs.hide_user_avatars,
            AvatarKind::Room => prefs.hide_room_avatars,
            AvatarKind::Space => prefs.hide_space_avatars,
        };
        let is_hidden = is_kind_hidden || (self.is_invite && prefs.hide_invite_avatars);
        is_hidden && self.clicked_image_uri.as_ref() != Some(&image.uri)
    }

    /// Fetches this avatar's image, or starts decoding it if it has been fetched already.
    fn load_image(&mut self, cx: &mut Cx) {
        let Some(image_uri) = self.avatar_image.as_ref().map(|image| image.uri.clone()) else { return };
        match avatar_cache::get_or_fetch_avatar(cx, &image_uri) {
            AvatarCacheEntry::Loaded(data) => {
                let img_ref = self.image(cx, ids!(img_view.img));
                self.display_state = match utils::load_image_with_cache_key(&img_ref, cx, Path::new(image_uri.as_str()), data) {
                    Ok(()) if img_ref.has_content() => AvatarDisplayState::Image,
                    Ok(()) => AvatarDisplayState::ImageLoading,
                    Err(_) => AvatarDisplayState::Text,
                };
                self.update_visibility(cx);
            }
            // Once it's fetched, everything gets redrawn, which brings us back here.
            AvatarCacheEntry::Requested => {}
            AvatarCacheEntry::Failed(reason) => if self.clicked_image_uri.as_ref() == Some(&image_uri) {
                // The user can click this avatar again to retry.
                self.clicked_image_uri = None;
                self.update_visibility(cx);
                enqueue_popup_notification(format!("Couldn't load this image: {reason}"), PopupKind::Error, Some(5.0));
            }
        }
    }

    /// Shows this avatar's image if it's ready and isn't hidden, or its text label otherwise.
    fn update_visibility(&mut self, cx: &mut Cx) {
        self.is_image_hidden = self.should_hide_image(cx);
        let show_img = self.display_state == AvatarDisplayState::Image
            && !self.is_image_hidden
            && self.image(cx, ids!(img_view.img)).has_content();
        self.view(cx, ids!(img_view)).set_visible(cx, show_img);
        self.view(cx, ids!(text_view)).set_visible(cx, !show_img);

        let can_click_to_show = self.click_to_show && self.is_image_hidden;
        if self.click_to_show {
            let is_fetching_clicked_image = self.display_state == AvatarDisplayState::ImageNotFetched
                && self.avatar_image.as_ref().is_some_and(|image| self.clicked_image_uri.as_ref() == Some(&image.uri));
            self.lazy_view(cx, ids!(text_view.show_image_label)).set_visible(cx, can_click_to_show);
            self.lazy_view(cx, ids!(text_view.loading_spinner)).set_visible(cx, is_fetching_clicked_image);
        }
        // Without a cursor, this avatar leaves clicks and hovers to its parent, e.g., a list row.
        self.view.cursor = (self.info.is_some() || can_click_to_show).then_some(MouseCursor::Hand);
    }

    /// Sets the text content of this avatar, making the user name visible
    /// and the image invisible.
    ///
    /// ## Arguments
    /// * `info`: information about the user represented by this avatar, including a tuple of
    ///   the user ID, displayable user name, and room ID.
    ///   * Set this to `Some` to enable a user to click/tap on the Avatar itself.
    ///   * Set this to `None` to disable the click/tap action.
    /// * `username`: the displayable text for this avatar, either a user name or user ID.
    ///   Only the first non-`@` letter (Unicode grapheme) is displayed.
    pub fn show_text<T: AsRef<str>>(
        &mut self,
        cx: &mut Cx,
        bg_color: Option<TextAvatarBgColor>,
        info: Option<AvatarInfo>,
        username: T,
    ) {
        self.info = info.map(|info| info.with_avatar_state(AvatarState::Unknown));
        self.set_text(cx, username.as_ref());

        // Apply background color if provided
        if let Some(bgc) = bg_color {
            self.set_text_bg_color(cx, bgc);
        }
    }

    fn set_text_bg_color(&mut self, cx: &mut Cx, bg_color: TextAvatarBgColor) {
        self.applied_text_bg_color = Some(bg_color);
        let color = match bg_color {
            TextAvatarBgColor::Default     => self.text_bg_color,
            TextAvatarBgColor::Accent      => self.text_bg_color_accent,
            TextAvatarBgColor::Disabled    => self.text_bg_color_disabled,
            TextAvatarBgColor::UnknownRoom => self.text_bg_color_unknown_room,
        };
        let text_view = self.view(cx, ids!(text_view));
        set_view_bg_color(cx, &text_view, color);
    }

    /// Sets the image content of this avatar, making the image visible
    /// and the user name text invisible.
    ///
    /// The image gets fetched once this avatar is drawn, but only if it isn't hidden.
    /// The text label is shown instead if the image is hidden or couldn't be loaded,
    /// or until it has been fetched and decoded.
    ///
    /// ## Arguments
    /// * `image`: the avatar image to show.
    /// * All others are the same as in [`Avatar::show_text()`].
    pub fn show_image<T: AsRef<str>>(
        &mut self,
        cx: &mut Cx,
        bg_color: Option<TextAvatarBgColor>,
        info: Option<AvatarInfo>,
        username: T,
        image: &AvatarImage,
    ) {
        self.info = info.map(|info| info.with_avatar_state(AvatarState::Known(Some(image.uri.clone()))));
        self.set_text_label(cx, username.as_ref());
        if let Some(bgc) = bg_color {
            self.set_text_bg_color(cx, bgc);
        }
        // Some widgets set the same image every time they're drawn, so we keep what we already have of it.
        if self.avatar_image.as_ref() != Some(image) {
            self.avatar_image = Some(image.clone());
            self.display_state = AvatarDisplayState::ImageNotFetched;
            self.redraw(cx);
        }
        self.update_visibility(cx);
    }

    /// Like [`Avatar::show_image()`], but for an image that the user picked themself, which is never hidden.
    pub fn show_picked_image(&mut self, cx: &mut Cx, texture: Texture) {
        self.image(cx, ids!(img_view.img)).set_texture(cx, Some(texture));
        self.info = None;
        self.display_state = AvatarDisplayState::Image;
        self.avatar_image = None;
        self.update_visibility(cx);
    }

    /// Sets the given avatar and returns a displayable username based on the
    /// given profile and user ID of the sender of the event with the given event ID.
    ///
    /// If the user profile is not ready, this function will submit an async request
    /// to fetch the user profile from the server, but only if the event ID is `Some`.
    /// For Read Receipt cases, there is no user profile. The Avatar cache is taken from the sender's profile
    ///
    /// This function will always choose a nice, displayable username and avatar.
    ///
    /// The specific behavior is as follows:
    /// * If the timeline event's sender profile *is* ready, then the `username` and `avatar`
    ///   will be the user's display name and avatar image, if available.
    ///   * If it's not ready, we attempt to fetch the user info from the user profile cache.
    /// * If no avatar image is available, then the `avatar` will be set to the first character
    ///   of the user's display name, if available.
    /// * If the user's display name is not available or has not been set, the user ID
    ///   will be used for the `username`, and the first character of the user ID for the `avatar`.
    /// * If the timeline event's sender profile isn't ready and the user ID isn't found in
    ///   our user profile cache , then the `username` and `avatar`  will be the user ID
    ///   and the first character of that user ID, respectively.
    ///
    /// If `is_clickable` is `true`, this Avatar will respond to clicks.
    ///
    /// ## Return
    /// Returns a tuple of:
    /// 1. The displayable name that should be used to populate the username field.
    /// 2. A boolean indicating whether the user's profile is known, such that
    ///    this function doesn't need to be called again for the same profile.
    pub fn set_avatar_and_get_name(
        &mut self,
        cx: &mut Cx,
        timeline_kind: &TimelineKind,
        avatar_user_id: &UserId,
        avatar_profile_opt: Option<&TimelineDetails<Profile>>,
        event_id: Option<&EventId>,
        is_clickable: bool,
    ) -> (RoomMemberName, bool) {
        // A closure to get the user's displayable name and avatar from the cache.
        // This is only used if those timeline details are not `Ready`.
        let try_get_cached_username_avatar = || {
            user_profile_cache::with_user_profile(
                cx,
                avatar_user_id.to_owned(),
                Some(timeline_kind.room_id()),
                true,
                |profile, rooms| {
                    rooms.get(timeline_kind.room_id()).and_then(|entry| entry.loaded_with_profile()).map(|rm| {
                        (
                            rm.display_name().map(|n| n.to_owned()),
                            rm.name_ambiguous(),
                            AvatarState::Known(rm.avatar_url().map(|u| u.to_owned())),
                        )
                    })
                    // A user's global profile doesn't tell whether their name is ambiguous within this room.
                    .unwrap_or_else(|| (profile.username.clone(), false, profile.avatar_state.clone()))
                }
            )
        };

        // Get the display name and avatar URL from the user's profile, if available,
        // or if the profile isn't ready, fall back to querying our user profile cache.
        let timeline_details = match avatar_profile_opt {
            Some(TimelineDetails::Ready(profile)) => Some((
                profile.display_name.clone(),
                profile.display_name_ambiguous,
                AvatarState::Known(profile.avatar_url.clone()),
            )),
            Some(TimelineDetails::Unavailable) => {
                if let Some(event_id) = event_id {
                    submit_async_request(MatrixRequest::FetchDetailsForEvent {
                        timeline_kind: timeline_kind.clone(),
                        event_id: event_id.to_owned(),
                    });
                }
                None
            }
            _ => None,
        };
        let (username_opt, is_ambiguous, avatar_state) = timeline_details
            .or_else(try_get_cached_username_avatar)
            .unwrap_or((None, false, AvatarState::Unknown));
        // A user ID is never ambiguous.
        let is_ambiguous = is_ambiguous && username_opt.is_some();

        // Set sender to the display name if available, otherwise the user id.
        let username = username_opt
            .clone()
            .unwrap_or_else(|| avatar_user_id.to_string());

        let info = is_clickable.then(|| AvatarInfo {
            user_id: avatar_user_id.to_owned(),
            username: username_opt,
            room_id: timeline_kind.room_id().to_owned(),
        });
        // Set the sender's avatar image, or use the username if they don't have one.
        match avatar_state.uri() {
            Some(uri) => self.show_image(cx, None, info, &username, &AvatarImage::of_user(avatar_user_id, uri.clone())),
            None => self.show_text(cx, None, info, &username),
        }
        (
            RoomMemberName { name: username, is_ambiguous },
            !matches!(avatar_state, AvatarState::Unknown),
        )
    }
}

/// The name to show for a user in a room.
#[derive(Clone, Debug)]
pub struct RoomMemberName {
    /// The user's display name, or their user ID if they don't have one.
    pub name: String,
    /// Whether another member of the room has the same display name.
    pub is_ambiguous: bool,
}

impl AvatarRef {
    /// Sets whether this avatar is the one of an invite's room or inviter, which the user can choose to hide.
    ///
    /// This takes effect the next time this avatar gets drawn.
    pub fn set_is_invite(&self, is_invite: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.is_invite = is_invite;
        }
    }

    /// Shows the given user's avatar image, or the first letter of their name if they don't have one.
    ///
    /// This avatar isn't clickable, so clicks on it go to its parent, e.g., a list row.
    pub fn show_user(
        &self,
        cx: &mut Cx,
        user_id: &UserId,
        avatar_url: Option<&OwnedMxcUri>,
        name: &str,
        bg_color: Option<TextAvatarBgColor>,
    ) {
        match avatar_url {
            Some(uri) => self.show_image(cx, bg_color, None, name, &AvatarImage::of_user(user_id, uri.clone())),
            None => self.show_text(cx, bg_color, None, name),
        }
    }

    /// Like [`AvatarRef::show_user()`], but for the avatar of a room or space.
    pub fn show_room(&self, cx: &mut Cx, room_avatar: &RoomAvatar, bg_color: Option<TextAvatarBgColor>) {
        match &room_avatar.image {
            Some(image) => self.show_image(cx, bg_color, None, &room_avatar.first_letter, image),
            None => self.show_text(cx, bg_color, None, &room_avatar.first_letter),
        }
    }

    /// See [`Avatar::show_text()`].
    pub fn show_text<T: AsRef<str>>(
        &self,
        cx: &mut Cx,
        bg_color: Option<TextAvatarBgColor>,
        info: Option<AvatarInfo>,
        username: T,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_text(cx, bg_color, info, username);
        }
    }

    /// See [`Avatar::show_image()`].
    pub fn show_image<T: AsRef<str>>(
        &self,
        cx: &mut Cx,
        bg_color: Option<TextAvatarBgColor>,
        info: Option<AvatarInfo>,
        username: T,
        image: &AvatarImage,
    ) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_image(cx, bg_color, info, username, image);
        }
    }

    /// See [`Avatar::show_picked_image()`].
    pub fn show_picked_image(&self, cx: &mut Cx, texture: Texture) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show_picked_image(cx, texture);
        }
    }

    /// Like [`Avatar::set_avatar_and_get_name()`], but only returns the user's name.
    pub fn set_avatar_and_get_username(
        &self,
        cx: &mut Cx,
        timeline_kind: &TimelineKind,
        avatar_user_id: &UserId,
        avatar_profile_opt: Option<&TimelineDetails<Profile>>,
        event_id: Option<&EventId>,
        is_clickable: bool,
    ) -> (String, bool) {
        let (name, is_drawn) = self.set_avatar_and_get_name(
            cx,
            timeline_kind,
            avatar_user_id,
            avatar_profile_opt,
            event_id,
            is_clickable,
        );
        (name.name, is_drawn)
    }

    /// Like [`AvatarRef::set_avatar_and_get_username()`], but also returns whether the user's name is ambiguous.
    ///
    /// See [`Avatar::set_avatar_and_get_name()`].
    pub fn set_avatar_and_get_name(
        &self,
        cx: &mut Cx,
        timeline_kind: &TimelineKind,
        avatar_user_id: &UserId,
        avatar_profile_opt: Option<&TimelineDetails<Profile>>,
        event_id: Option<&EventId>,
        is_clickable: bool,
    ) -> (RoomMemberName, bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.set_avatar_and_get_name(
                cx,
                timeline_kind,
                avatar_user_id,
                avatar_profile_opt,
                event_id,
                is_clickable,
            )
        } else {
            (RoomMemberName { name: avatar_user_id.to_string(), is_ambiguous: false }, false)
        }
    }
}

/// Draws the given avatars in a row, each one slightly overlapping the one before it.
pub fn draw_stacked_avatars<'a>(cx: &mut Cx2d, scope: &mut Scope, avatars: impl Iterator<Item = &'a AvatarRef>) {
    for (i, avatar) in avatars.enumerate() {
        let walk = get_stacked_avatar_walk(cx, i, avatar);
        let _ = avatar.draw_walk(cx, scope, walk);
    }
}

/// Returns how much room [`draw_stacked_avatars()`] takes up for the given fixed-size avatars.
pub fn get_stacked_avatars_size<'a>(cx: &mut Cx, avatars: impl Iterator<Item = &'a AvatarRef>) -> DVec2 {
    let mut size = DVec2::default();
    for (i, avatar) in avatars.enumerate() {
        let walk = get_stacked_avatar_walk(cx, i, avatar);
        let (Size::Fixed(width), Size::Fixed(height)) = (walk.width, walk.height) else { continue };
        size.x += walk.margin.left + width + walk.margin.right;
        size.y = size.y.max(walk.margin.top + height + walk.margin.bottom);
    }
    size
}

/// Returns the walk of the `i`th avatar in a stack, which overlaps the one before it.
fn get_stacked_avatar_walk(cx: &mut Cx, i: usize, avatar: &AvatarRef) -> Walk {
    let mut walk = avatar.walk(cx);
    if i > 0 {
        walk.margin.left = -STACKED_AVATAR_OVERLAP;
    }
    walk
}

impl SelectedRoom {
    /// Returns the avatar to show for this room/space, which has no image until we know whether there is one.
    pub fn get_or_fetch_avatar(&self, cx: &mut Cx) -> RoomAvatar {
        let room_id = self.room_id();
        let avatar = if matches!(self, SelectedRoom::Space { .. }) {
            // Spaces aren't in the rooms list, but the spaces bar knows the top-level joined ones.
            cx.has_global::<SpacesBarRef>()
                .then(|| cx.get_global::<SpacesBarRef>().get_space_avatar(room_id))
                .flatten()
                .or_else(|| match room_preview_cache::get_or_fetch_room_preview(cx, (&**room_id).into(), &[]) {
                    CachedRoomPreview::Loaded(preview) => Some(preview.room_avatar.clone()),
                    CachedRoomPreview::Requested => None,
                })
        } else {
            cx.has_global::<RoomsListRef>()
                .then(|| cx.get_global::<RoomsListRef>().get_room_avatar(room_id))
                .flatten()
        };
        avatar.unwrap_or_else(|| RoomAvatar::new(self.room_name(), None, &[]))
    }
}

/// Information about the user represented by a clickable avatar.
pub struct AvatarInfo {
    pub user_id: OwnedUserId,
    pub username: Option<String>,
    pub room_id: OwnedRoomId,
}
impl AvatarInfo {
    fn with_avatar_state(self, avatar_state: AvatarState) -> UserProfileAndRoomId {
        let Self { user_id, username, room_id } = self;
        UserProfileAndRoomId {
            user_profile: UserProfile { user_id, username, avatar_state },
            room_id,
        }
    }
}


/// Whose avatar it is, since the user can choose to hide each kind of avatar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarKind {
    /// The current user, whose avatar is never hidden because they already know what it looks like.
    OwnUser,
    OtherUser,
    Room,
    Space,
}

/// The image of an avatar, which an [`Avatar`] only fetches once it's drawn and isn't hidden.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AvatarImage {
    pub uri: OwnedMxcUri,
    pub kind: AvatarKind,
}
impl AvatarImage {
    /// Returns the image at the given URI as the avatar of the given user.
    pub fn of_user(user_id: &UserId, uri: OwnedMxcUri) -> Self {
        let is_own = current_user_id().is_some_and(|own_user_id| own_user_id == user_id);
        Self { uri, kind: if is_own { AvatarKind::OwnUser } else { AvatarKind::OtherUser } }
    }
}

/// The currently-known state of a user's avatar.
#[derive(Clone, Debug, Default)]
pub enum AvatarState {
    /// It isn't yet known if this user has an avatar.
    #[default] Unknown,
    /// It is known that this user does or does not have an avatar.
    Known(Option<OwnedMxcUri>),
}
impl AvatarState {
    /// Returns the avatar URI, if this user is known to have an avatar.
    pub fn uri(&self) -> Option<&OwnedMxcUri> {
        if let Self::Known(Some(uri)) = self {
            Some(uri)
        } else {
            None
        }
    }

    /// Returns true if this `AvatarState` indicates that the user has an avatar.
    pub fn has_avatar(&self) -> bool {
        self.uri().is_some()
    }
}
