//! The rules ucs reads (ruletypes.h defaults), loaded like RuleManager::LoadRules.

use crate::text::to_int;

#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub enable_mail_key_ip_verification: bool,
    pub enable_anti_spam: bool,
    pub channels_ignore_name_filter: bool,
    pub max_permanent_player_channels: i32,
    pub min_status_to_bypass_anti_spam: i32,
    pub minimum_messages_per_interval: i32,
    pub maximum_messages_per_interval: i32,
    pub max_messages_before_kick: i32,
    pub interval_duration_ms: i32,
    pub karma_global_chat_limit: i32,
    pub global_chat_level_limit: i32,
    pub mail_expire_trash: i32,
    pub mail_expire_read: i32,
    pub mail_expire_unread: i32,
    pub required_status_admin: i32,
    pub required_status_list_all: i32,
    pub delete_timer: i32,
    pub resend_delay_base_ms: i32,
    pub resend_delay_factor: f32,
    pub resend_delay_min_ms: i32,
    pub resend_delay_max_ms: i32,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            enable_mail_key_ip_verification: true,
            enable_anti_spam: true,
            channels_ignore_name_filter: false,
            max_permanent_player_channels: 0,
            min_status_to_bypass_anti_spam: 100,
            minimum_messages_per_interval: 4,
            maximum_messages_per_interval: 12,
            max_messages_before_kick: 20,
            interval_duration_ms: 60000,
            karma_global_chat_limit: 72,
            global_chat_level_limit: 8,
            mail_expire_trash: 0,
            mail_expire_read: 31536000,
            mail_expire_unread: 31536000,
            required_status_admin: 251,
            required_status_list_all: 251,
            delete_timer: 1440,
            resend_delay_base_ms: 100,
            resend_delay_factor: 1.5,
            resend_delay_min_ms: 300,
            resend_delay_max_ms: 5000,
        }
    }
}

/// Strings::ToBool
fn to_bool(s: &str) -> bool {
    ["true", "y", "yes", "on", "enable", "enabled"]
        .iter()
        .any(|w| s.contains(w))
        || to_int(s.as_bytes()) != 0
}

/// Strings::ToFloat: whole string must parse, else 0.
fn to_float(s: &str) -> f32 {
    s.trim_start().parse().unwrap_or(0.0)
}

impl Rules {
    /// RuleManager::SetRule for the rules we know; others are ignored like rules ucs never reads.
    pub fn set(&mut self, name: &str, v: &str) {
        let i = || to_int(v.as_bytes());
        match name {
            "Chat:EnableMailKeyIPVerification" => self.enable_mail_key_ip_verification = to_bool(v),
            "Chat:EnableAntiSpam" => self.enable_anti_spam = to_bool(v),
            "Chat:ChannelsIgnoreNameFilter" => self.channels_ignore_name_filter = to_bool(v),
            "Chat:MaxPermanentPlayerChannels" => self.max_permanent_player_channels = i(),
            "Chat:MinStatusToBypassAntiSpam" => self.min_status_to_bypass_anti_spam = i(),
            "Chat:MinimumMessagesPerInterval" => self.minimum_messages_per_interval = i(),
            "Chat:MaximumMessagesPerInterval" => self.maximum_messages_per_interval = i(),
            "Chat:MaxMessagesBeforeKick" => self.max_messages_before_kick = i(),
            "Chat:IntervalDurationMS" => self.interval_duration_ms = i(),
            "Chat:KarmaGlobalChatLimit" => self.karma_global_chat_limit = i(),
            "Chat:GlobalChatLevelLimit" => self.global_chat_level_limit = i(),
            "Mail:ExpireTrash" => self.mail_expire_trash = i(),
            "Mail:ExpireRead" => self.mail_expire_read = i(),
            "Mail:ExpireUnread" => self.mail_expire_unread = i(),
            "Channels:RequiredStatusAdmin" => self.required_status_admin = i(),
            "Channels:RequiredStatusListAll" => self.required_status_list_all = i(),
            "Channels:DeleteTimer" => self.delete_timer = i(),
            "Network:ResendDelayBaseMS" => self.resend_delay_base_ms = i(),
            "Network:ResendDelayFactor" => self.resend_delay_factor = to_float(v),
            "Network:ResendDelayMinMS" => self.resend_delay_min_ms = i(),
            "Network:ResendDelayMaxMS" => self.resend_delay_max_ms = i(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_parses_like_rulemanager() {
        let mut r = Rules::default();
        r.set("Chat:EnableAntiSpam", "false");
        r.set("Chat:EnableMailKeyIPVerification", "0");
        r.set("Chat:MinStatusToBypassAntiSpam", "80");
        r.set("Network:ResendDelayFactor", "1.5000000000000");
        r.set("Chat:ChannelsIgnoreNameFilter", "yes");
        r.set("Bogus:Rule", "1");
        assert!(
            !r.enable_anti_spam
                && !r.enable_mail_key_ip_verification
                && r.channels_ignore_name_filter
        );
        assert_eq!(r.min_status_to_bypass_anti_spam, 80);
        assert_eq!(r.resend_delay_factor, 1.5);
        assert!(to_bool("1") && !to_bool("") && !to_bool("false"));
    }
}
