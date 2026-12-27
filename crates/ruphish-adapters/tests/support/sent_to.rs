//! The participant an identified campaign shows for a message it sends.
use ruphish_application::{
    campaign::{Campaign, Participant},
    delivery::MessageInput,
    reporting::ParticipantReference,
};

#[allow(dead_code)] // Not every test binary reads progress by participant.
pub fn participant<'a>(campaign: &'a Campaign, message: &MessageInput) -> &'a Participant {
    campaign
        .participants
        .iter()
        .find(|p| p.view.label == message.recipient.email)
        .unwrap()
}
/// How the participant's delivery and history are selected.
pub fn selector(campaign: &Campaign, message: &MessageInput) -> ParticipantReference {
    let view = &participant(campaign, message).view;
    view.reference.clone().unwrap()
}
