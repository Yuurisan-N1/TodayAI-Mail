use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub unread: Option<bool>,
    #[serde(default)]
    pub limit: Option<usize>,
    /// Bypass the reply cache and ask Today again, then refresh the
    /// cache. For one time codes, where a cached reply can be stale.
    #[serde(default)]
    pub fresh: Option<bool>,
}

impl ListQuery {
    pub fn normalized(&self) -> ListQuery {
        let clean = |value: &Option<String>| {
            value
                .as_ref()
                .map(|item| item.trim().to_string())
                .filter(|item| !item.is_empty())
        };
        ListQuery {
            from: clean(&self.from),
            to: clean(&self.to),
            subject: clean(&self.subject),
            since: clean(&self.since),
            unread: self.unread,
            limit: self.limit.map(|value| value.clamp(1, 25)),
            fresh: self.fresh,
        }
    }

    pub fn cache_key(&self) -> String {
        // fresh decides whether the cache is read, it is not part of
        // what is cached, so it stays out of the key.
        let mut keyed = self.clone();
        keyed.fresh = None;
        serde_json::to_string(&keyed).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GetQuery {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
    /// Local Today account id that owns the recipient Gmail. Filled in
    /// by the server from the account map when indexing list results,
    /// never sent to the model.
    #[serde(default)]
    pub account_id: Option<String>,
    /// Bypass the reply cache and ask Today again, then refresh the
    /// cache. For one time codes, where a cached reply can be stale.
    #[serde(default)]
    pub fresh: Option<bool>,
}

impl GetQuery {
    pub fn cache_key(&self) -> String {
        let mut keyed = self.clone();
        keyed.fresh = None;
        serde_json::to_string(&keyed).unwrap_or_default()
    }

    pub fn has_locator(&self) -> bool {
        let non_empty = |value: &Option<String>| {
            value
                .as_ref()
                .map(|item| !item.trim().is_empty())
                .unwrap_or(false)
        };
        non_empty(&self.id) || non_empty(&self.from) || non_empty(&self.subject)
    }
}

pub fn inbox_prompt(query: &ListQuery) -> String {
    let mut lines = Vec::new();
    if let Some(from) = &query.from {
        lines.push(format!(
            "List the newest emails sent by \"{}\" in the Gmail inbox of \"{}\", newest first.",
            from,
            query.to.clone().unwrap_or_default()
        ));
    } else {
        lines.push(format!(
            "List the newest emails in the Gmail inbox of \"{}\", newest first.",
            query.to.clone().unwrap_or_default()
        ));
    }
    lines.push("Search the inbox carefully and completely before you reply.".to_string());
    lines.push("Read only the exact recipient address named above, ignoring case. Never substitute a similar or closest Gmail account. If that exact address is not connected to this Today user, reply {\"ok\":true,\"messages\":[]} and read no other account.".to_string());
    lines.push("Match the sender by its email address, ignoring case and the display name around it. Include an email only when its sender address matches.".to_string());
    if let Some(subject) = &query.subject {
        lines.push(format!(
            "Only include emails whose subject contains \"{}\", ignoring case.",
            subject
        ));
    }
    if let Some(since) = &query.since {
        lines.push(format!(
            "Only include emails received on or after {}.",
            since
        ));
    }
    if let Some(unread) = query.unread {
        lines.push(if unread {
            "Only include unread emails.".to_string()
        } else {
            "Only include read emails.".to_string()
        });
    }
    match query.limit {
        Some(value) => lines.push(format!(
            "Return at most {} emails, the newest first. If there are fewer, return all of them. Before you reply, recount the emails and make sure none is missing and none is extra.",
            value
        )),
        None => lines.push(
            "Return all of them. Before you reply, recount the emails and make sure none is missing and none is extra.".to_string(),
        ),
    }
    lines.push("For each email include: id, from, to, subject, date, snippet, unread, otp, urls.".to_string());
    lines.push("Extract otp from the subject or snippet: the verification, login, or one time code exactly as written, 4 to 12 alphanumeric characters, hyphens allowed. Do not use a phone number, date, price, order number, or ordinary word. Use null when there is no such code.".to_string());
    lines.push("Extract urls from the snippet: every http or https URL in order of appearance, verification, reset password, and login links first when present. Use an empty array when there is no URL.".to_string());
    lines.push("Read the Gmail inbox live right now. Do not rely on memory or any earlier answer in this conversation.".to_string());
    lines.push("Reply ONLY with JSON exactly in this shape, nothing else:".to_string());
    lines.push("{\"ok\":true,\"messages\":[{\"id\":\"\",\"from\":\"\",\"to\":\"\",\"subject\":\"\",\"date\":\"\",\"snippet\":\"\",\"unread\":false,\"otp\":null,\"urls\":[]}]}".to_string());
    lines.push("Never include the full body, never invent emails. If nothing matches, reply {\"ok\":true,\"messages\":[]}. All emails must be real entries from the inbox.".to_string());
    lines.join("\n")
}

pub fn get_prompt(query: &GetQuery) -> String {
    let mut lines = vec![
        "You are Today Gmail, a JSON only mail backend. Use the Gmail connection of this account. Task GET ONE EMAIL. Return ONLY one JSON object with no markdown and no prose.".to_string(),
        "Schema: {\"ok\":true,\"message\":{\"id\":\"\",\"from\":\"\",\"to\":\"\",\"cc\":\"\",\"subject\":\"\",\"date\":\"\",\"body_text\":\"\",\"attachments\":[],\"truncated\":false,\"otp\":null,\"urls\":[]}}".to_string(),
        "Rules: return the complete plain text body, never summarize, set truncated true only if the body was cut, never invent data, if no email matches return {\"ok\":false,\"error\":\"not_found\"}. When a target recipient is given, match that exact address ignoring case and never substitute a similar or closest Gmail account; if the exact address is not connected, return {\"ok\":false,\"error\":\"not_found\"}.".to_string(),
        "Extract otp from the subject or body: the verification, login, or one time code exactly as written, 4 to 12 alphanumeric characters, hyphens allowed. Do not use a phone number, date, price, order number, or ordinary word. Use null when there is no such code.".to_string(),
        "Extract urls from the body: every http or https URL in order of appearance, verification, reset password, and login links first when present. Use an empty array when there is no URL.".to_string(),
    ];
    if let Some(id) = &query.id {
        lines.push(format!("Target id: {}", id));
    }
    if let Some(from) = &query.from {
        lines.push(format!("Target from: {}", from));
    }
    if let Some(to) = &query.to {
        lines.push(format!("Target to: {}", to));
    }
    if let Some(subject) = &query.subject {
        lines.push(format!("Target subject: {}", subject));
    }
    if let Some(date) = &query.date {
        lines.push(format!("Target date: {}", date));
    }
    lines.join("\n")
}

pub fn repair_prompt(original: &str, raw: &str) -> String {
    let cut: String = raw.chars().take(4000).collect();
    format!(
        "Your previous answer was not valid JSON for the required schema. Return ONLY the corrected JSON object with no markdown and no prose.\nTask: {}\nPrevious answer: {}",
        original.trim(), cut
    )
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_prompt_keeps_filters_and_extraction() {
        let query = ListQuery {
            from: Some("sender@example.com".to_string()),
            to: Some("you@gmail.com".to_string()),
            subject: Some("verify".to_string()),
            since: Some("2026-12-24".to_string()),
            unread: Some(true),
            limit: Some(10),
            fresh: None,
        };
        let prompt = inbox_prompt(&query);
        assert!(prompt.contains("subject contains \"verify\""));
        assert!(prompt.contains("on or after 2026-12-24"));
        assert!(prompt.contains("Only include unread emails"));
        assert!(prompt.contains("4 to 12 alphanumeric characters"));
        assert!(prompt.contains("\"otp\":null,\"urls\":[]"));
        assert!(prompt.contains("Never substitute a similar or closest Gmail account"));
        assert!(!prompt.contains("read the closest Gmail account"));
    }

    #[test]
    fn fresh_does_not_change_the_cache_key() {
        let plain = ListQuery {
            from: Some("sender@example.com".to_string()),
            to: Some("you@gmail.com".to_string()),
            ..Default::default()
        };
        let mut fresh = plain.clone();
        fresh.fresh = Some(true);
        assert_eq!(plain.cache_key(), fresh.cache_key());
        let plain_get = GetQuery {
            id: Some("abc".to_string()),
            ..Default::default()
        };
        let mut fresh_get = plain_get.clone();
        fresh_get.fresh = Some(true);
        assert_eq!(plain_get.cache_key(), fresh_get.cache_key());
    }

    #[test]
    fn get_prompt_keeps_extraction() {
        let prompt = get_prompt(&GetQuery::default());
        assert!(prompt.contains("Extract otp from the subject or body"));
        assert!(prompt.contains("Extract urls from the body"));
        assert!(prompt.contains("\"otp\":null,\"urls\":[]"));
    }
}
