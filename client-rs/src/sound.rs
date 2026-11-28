#[derive(Clone, Copy, Debug)]
pub enum SoundKind {
    MicMute,
    MicUnmute,
    HeadsetMute,
    HeadsetUnmute,
    JoinChannel,
    LeaveChannel,
    UserJoin,
    UserLeave,
}

pub fn play(settings: &crate::settings::Settings, kind: SoundKind) {
    let enabled = match kind {
        SoundKind::MicMute => settings.sound_mic_mute,
        SoundKind::MicUnmute => settings.sound_mic_unmute,
        SoundKind::HeadsetMute => settings.sound_headset_mute,
        SoundKind::HeadsetUnmute => settings.sound_headset_unmute,
        SoundKind::JoinChannel => settings.sound_join_channel,
        SoundKind::LeaveChannel => settings.sound_leave_channel,
        SoundKind::UserJoin => settings.sound_user_join,
        SoundKind::UserLeave => settings.sound_user_leave,
    };
    if enabled {
        crate::platform::beep(kind);
    }
}
