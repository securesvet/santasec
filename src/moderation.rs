use crate::mail;

pub fn is_moderator(verified_email: &str) -> bool {
    matches_email(
        std::env::var("TREE_MODERATOR_EMAIL").ok().as_deref(),
        verified_email,
    )
}

fn matches_email(configured: Option<&str>, verified_email: &str) -> bool {
    configured.and_then(mail::address).as_deref() == Some(verified_email)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{account, trees};
    use axum::http::{HeaderMap, StatusCode};
    use rusqlite::Connection;

    #[test]
    fn only_the_configured_mailbox_is_authorized() {
        let configured = Some(" moderator@EXAMPLE.test ");
        assert!(matches_email(configured, "moderator@example.test"));
        assert!(!matches_email(configured, "other@example.test"));
        for value in [None, Some(""), Some("invalid")] {
            assert!(!matches_email(value, "moderator@example.test"));
        }
    }

    #[test]
    fn moderation_requires_a_valid_email_session() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(account::SCHEMA).unwrap();
        let headers = HeaderMap::new();
        assert_eq!(
            trees::moderator(&db, &headers).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
        let configured = std::env::var("TREE_MODERATOR_EMAIL")
            .ok()
            .and_then(|v| mail::address(&v));
        let visitor = if configured.as_deref() == Some("visitor@example.test") {
            "other@example.test"
        } else {
            "visitor@example.test"
        };
        let headers = account::test_session(&db, visitor);
        assert_eq!(
            trees::moderator(&db, &headers).unwrap_err().0,
            StatusCode::FORBIDDEN
        );
        let headers = if let Some(email) = configured {
            let session = account::test_session(&db, &email);
            trees::moderator(&db, &session).unwrap();
            session
        } else {
            headers
        };
        db.execute("DELETE FROM account_sessions", []).unwrap();
        assert_eq!(
            trees::moderator(&db, &headers).unwrap_err().0,
            StatusCode::UNAUTHORIZED
        );
    }
}
