//! `EQ::ProfanityManager` (common/profanity_manager.cpp): the `profanity_list` words, kept lower
//! case, and the redaction of chat text. Loaded at boot and on ServerOP_RefreshCensorship.

use crate::Server;

/// `REDACTION_LENGTH_MIN`
const MIN_LEN: usize = 3;

/// `RedactMessage`: every whole-word occurrence (case-insensitive) becomes `*`s; text under 3 or
/// from 4096 bytes is left alone.
pub fn redact(list: &[Vec<u8>], message: &mut [u8]) {
    if message.len() < MIN_LEN || message.len() >= 4096 {
        return;
    }
    let lower = message.to_ascii_lowercase();
    for word in list {
        let mut start = 0;
        while let Some(off) = lower
            .get(start..)
            .and_then(|t| t.windows(word.len()).position(|w| w == word.as_slice()))
        {
            let pos = start + off;
            let end = pos + word.len();
            if (end == lower.len() || !lower[end].is_ascii_alphabetic())
                && (pos == 0 || !lower[pos - 1].is_ascii_alphabetic())
            {
                message[pos..end].fill(b'*');
            }
            start = end;
        }
    }
}

impl Server {
    /// `LoadProfanityList`: entries under 3 letters are skipped, duplicates dropped. A failed
    /// read keeps nothing (the C++ clears the list first).
    pub async fn load_profanity(&mut self) {
        let table = self.db.t("profanity_list");
        let rows = self.db.raw(&format!("SELECT `word` FROM `{table}`")).await;
        self.profanity.clear();
        for r in rows {
            let w = r[0].as_deref().unwrap_or_default().to_ascii_lowercase();
            if w.len() >= MIN_LEN && !self.profanity.contains(&w) {
                self.profanity.push(w);
            }
        }
        crate::log!(Info, "Loaded [{}] profanity entries", self.profanity.len());
    }
}

impl Server {
    /// `ZoneDatabase::QGlobalPurge` (Zone's constructor): expired quest globals are deleted.
    /// A global with a NULL expdate stays (`NULL < now` is not true).
    pub async fn purge_quest_globals(&self) {
        let table = self.db.t("quest_globals");
        self.db
            .raw_ok(&format!(
                "DELETE FROM `{table}` WHERE expdate < {sql_unix}",
                sql_unix = eq_clock::sql_unix_time()
            ))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::redact;

    fn r(list: &[&str], m: &str) -> String {
        let l: Vec<Vec<u8>> = list.iter().map(|w| w.as_bytes().to_vec()).collect();
        let mut b = m.as_bytes().to_vec();
        redact(&l, &mut b);
        String::from_utf8(b).unwrap()
    }

    #[test]
    fn whole_words_only_any_case() {
        assert_eq!(r(&["darn"], "Darn it, DARN!"), "**** it, ****!");
        // inside a longer word it stays
        assert_eq!(r(&["darn"], "darning a sock darn"), "darning a sock ****");
        assert_eq!(r(&["darn"], "undarn"), "undarn");
    }

    #[test]
    fn short_and_long_text_untouched() {
        assert_eq!(r(&["dar"], "ab"), "ab");
        let long = "darn ".repeat(900);
        assert_eq!(r(&["darn"], &long), long);
    }
}
