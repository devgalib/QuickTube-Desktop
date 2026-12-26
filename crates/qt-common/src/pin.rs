//! The vault PIN: only a salted, slow hash is kept (Argon2id).
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};

pub fn hash(pin: &str) -> Option<String> {
    Argon2::default().hash_password(pin.as_bytes()).ok().map(|h| h.to_string())
}

pub fn matches(pin: &str, stored: &str) -> bool {
    PasswordHash::new(stored).is_ok_and(|h| Argon2::default().verify_password(pin.as_bytes(), &h).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pin_is_hashed_and_checked() {
        let stored = hash("1234").unwrap();
        assert!(stored.starts_with("$argon2id$") && !stored.contains("1234$"));
        assert!(matches("1234", &stored));
        assert!(!matches("4321", &stored));
        assert_ne!(hash("1234").unwrap(), stored);
        assert!(!matches("1234", "1234"));
    }
}
