use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use egui::Ui;

/// Delay after a wrong password before another attempt is accepted.
const RETRY_DELAY: Duration = Duration::from_secs(2);
const MIN_DIGITS: usize = 4;

/// Hash a numerical password for `eiger_tools_password_hash` (Argon2id, random salt).
pub fn hash_password(password: &str) -> Result<String> {
    ensure!(
        password.len() >= MIN_DIGITS && password.bytes().all(|b| b.is_ascii_digit()),
        "the password must be at least {MIN_DIGITS} digits (0-9 only)"
    );
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("cannot hash password: {e}"))
}

fn verify(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash)
        .is_ok_and(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// Password gate for the "Eiger Tools" section. Locked at startup, and permanently
/// so when the config file has no usable password hash.
#[derive(Default)]
pub struct ToolsLock {
    hash: Option<String>,
    unlocked: bool,
    input: String,
    last_failure: Option<Instant>,
}

impl ToolsLock {
    pub fn new(hash: Option<String>) -> Self {
        if hash.as_deref().is_some_and(|h| PasswordHash::new(h).is_err()) {
            eprintln!("Warning: eiger_tools_password_hash is not a valid hash; Eiger Tools stay locked");
            return Self::default();
        }
        Self { hash, ..Default::default() }
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked
    }

    pub fn lock(&mut self) {
        self.input.clear();
        self.unlocked = false;
    }

    fn try_unlock(&mut self, now: Instant) {
        if self.retry_wait(now).is_some() {
            return;
        }
        let password = std::mem::take(&mut self.input);
        self.unlocked = self.hash.as_deref().is_some_and(|h| verify(h, &password));
        self.last_failure = (!self.unlocked).then_some(now);
    }

    /// Time left until another attempt is accepted, if any.
    fn retry_wait(&self, now: Instant) -> Option<Duration> {
        RETRY_DELAY
            .checked_sub(now.saturating_duration_since(self.last_failure?))
            .filter(|d| !d.is_zero())
    }

    /// Password prompt, shown in place of the tools while locked.
    pub fn show(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        if self.hash.is_none() {
            ui.label("Locked: no valid eiger_tools_password_hash in the config file.");
            ui.label("Create one with: pumpkin --hash-password");
            return;
        }
        ui.label("Enter the numerical password");
        let wait = self.retry_wait(Instant::now());
        let total_w = ui.available_width(); // before ui.horizontal(), where it is unbounded
        let edit_h = ui.spacing().interact_size.y;
        ui.horizontal(|ui| {
            let edit = ui.add_sized(
                egui::vec2((total_w - 80.0).max(20.0), edit_h),
                egui::TextEdit::singleline(&mut self.input).password(true),
            );
            self.input.retain(|c| c.is_ascii_digit());
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = wait.is_none() && !self.input.is_empty();
            let clicked = ui.add_enabled(ready, egui::Button::new("Unlock")).clicked();
            if ready && (enter || clicked) {
                self.try_unlock(Instant::now());
            }
        });
        if !self.unlocked && self.last_failure.is_some() {
            ui.colored_label(ui.visuals().error_fg_color, "Wrong password");
            if let Some(wait) = self.retry_wait(Instant::now()) {
                ui.ctx().request_repaint_after(wait);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_salted_and_verify() {
        let a = hash_password("012345").unwrap();
        assert!(a.starts_with("$argon2id$") && !a.contains("012345"));
        assert_ne!(a, hash_password("012345").unwrap());
        assert!(verify(&a, "012345"));
        assert!(!verify(&a, "12345"));
        assert!(!verify(&a, ""));
    }

    #[test]
    fn rejects_non_numerical_passwords() {
        for bad in ["", "123", "12a4", "12 34", "１２３４"] {
            assert!(hash_password(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn stays_locked_without_a_valid_hash() {
        // A plain-text password in the config must not work either.
        for hash in [None, Some(String::new()), Some("1234".to_string())] {
            let mut lock = ToolsLock::new(hash);
            for input in ["", "1234"] {
                lock.last_failure = None;
                lock.input = input.into();
                lock.try_unlock(Instant::now());
                assert!(!lock.is_unlocked());
            }
        }
    }

    #[test]
    fn unlocks_relocks_and_delays_retries() {
        let mut lock = ToolsLock::new(Some(hash_password("4321").unwrap()));
        let t = Instant::now();
        assert!(!lock.is_unlocked());
        lock.input = "1111".into();
        lock.try_unlock(t);
        lock.input = "4321".into();
        lock.try_unlock(t + Duration::from_secs(1));
        assert!(!lock.is_unlocked(), "retry must wait");
        lock.try_unlock(t + RETRY_DELAY);
        assert!(lock.is_unlocked());
        assert!(lock.input.is_empty());
        lock.lock();
        assert!(!lock.is_unlocked());
    }
}
