//! The quick reply and the receipts that a notification's Reply and Mark as read send.

use matrix_sdk::{Room, RoomState};
use ruma::{
    api::client::receipt::create_receipt::v3::ReceiptType,
    events::{Mentions, receipt::ReceiptThread, relation::Thread, room::message::{Relation, RoomMessageEventContent}},
};
use crate::{shared::slash_commands::{self, SlashCommandOutcome}, sliding_sync::{UserPowerLevels, build_read_receipts}};
use super::{ReadTargets, ThreadReadTarget, status::ReplyFailure};

/// Returns the user's power levels in a room they can post a quick reply in, or `None` if they can't.
///
/// That's the composer's rule too, so unknown power levels don't stop the user from posting.
pub(crate) async fn get_quick_reply_power_levels(room: &Room) -> Option<UserPowerLevels> {
    let power_levels = UserPowerLevels::from_room(room, room.own_user_id()).await
        .unwrap_or_else(UserPowerLevels::assumed_until_fetched);
    (room.state() == RoomState::Joined && !room.is_tombstoned() && power_levels.can_send_message())
        .then_some(power_levels)
}

/// Builds a quick reply the way the composer would, or says why it can't be sent.
pub(crate) async fn build_quick_reply(
    room: &Room,
    text: &str,
    reply_thread: Option<&ThreadReadTarget>,
) -> Result<RoomMessageEventContent, ReplyFailure> {
    let Some(power_levels) = get_quick_reply_power_levels(room).await else { return Err(ReplyFailure::CannotPost) };
    let mut content = match slash_commands::parse_input(text, power_levels) {
        SlashCommandOutcome::Message(message) => message.with_mentions(Mentions::new()).to_content(),
        SlashCommandOutcome::Action(_) => return Err(ReplyFailure::CommandNotSent(None)),
        SlashCommandOutcome::Error(error) => return Err(ReplyFailure::CommandNotSent(Some(error))),
    };
    if let Some(thread) = reply_thread {
        content.relates_to = Some(Relation::Thread(Thread::plain(thread.root_event_id.clone(), thread.event_id.clone())));
    }
    Ok(content)
}

/// Sends the user's receipts for everything a notification showed, honoring receipt privacy.
pub(crate) async fn send_notification_receipts(
    room: &Room,
    targets: &ReadTargets,
    receipt_type: ReceiptType,
) -> matrix_sdk::Result<()> {
    if let Some(event_id) = &targets.main {
        room.send_multiple_receipts(build_read_receipts(event_id.clone(), &receipt_type)).await?;
    }
    for thread in &targets.threads {
        room.send_single_receipt(
            receipt_type.clone(),
            ReceiptThread::Thread(thread.root_event_id.clone()),
            thread.event_id.clone(),
        ).await?;
    }
    Ok(())
}
