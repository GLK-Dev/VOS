//! Session registry: login creates a session, logout revokes it.

use std::collections::HashMap;

pub struct Session {
    pub user: String,
    pub revoked: bool,
}

#[derive(Default)]
pub struct SessionStore {
    sessions: HashMap<String, Session>,
    next_id: u64,
}

impl SessionStore {
    /// Create a session for a user after a successful login.
    pub fn create_session(&mut self, user: &str) -> String {
        self.next_id += 1;
        let id = format!("s{}", self.next_id);
        self.sessions.insert(id.clone(), Session { user: user.to_string(), revoked: false });
        id
    }

    /// Revoke a session on logout; all of its tokens stop working.
    pub fn revoke_session(&mut self, id: &str) -> bool {
        match self.sessions.get_mut(id) {
            Some(session) => {
                session.revoked = true;
                true
            }
            None => false,
        }
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.sessions.get(id).is_some_and(|s| !s.revoked)
    }
}
