//! Account authorization rules shared by every transport.

pub mod password;
pub mod preferences;

/// The authenticated identity and its revocation generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    /// Persistent user identifier.
    pub id: i64,
    /// Incremented when credentials or account privileges change.
    pub epoch: i64,
}

/// A capability granted by persisted role mappings, never inferred from a role's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Read shared resources, campaigns, results and integration history.
    View,
    /// Change shared work or cause external effects such as sending mail.
    Modify,
    /// Administer accounts, company policy and the starter catalog.
    Administer,
}

impl Permission {
    /// Stable identifier in storage and API responses.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::View => "view_objects",
            Self::Modify => "modify_objects",
            Self::Administer => "modify_system",
        }
    }

    /// Whether persisted permission identifiers include this capability.
    pub fn granted_by(self, permissions: &[String]) -> bool {
        permissions.iter().any(|slug| slug == self.slug())
    }
}

/// Role metadata and effective permissions loaded from persistent storage.
#[derive(Clone, Debug)]
pub struct Role {
    /// Persistent role identifier.
    pub id: i64,
    /// Legacy role slug.
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Permissions, including custom persisted role mappings.
    pub permissions: Vec<String>,
}

/// A backend account; deliberately not serializable or printable.
#[derive(Clone)]
pub struct Account {
    /// Optional account-owned language, format and time-zone overrides.
    pub preferences: crate::account::preferences::Preferences,
    /// User identifier and revocation generation.
    pub identity: Identity,
    /// Login name, preserved without normalization.
    pub username: String,
    /// Encoded password hash, never sent to clients.
    pub hash: String,
    /// Legacy API credential, only disclosed by authorized wire contracts.
    pub api_key: String,
    /// Current role and permissions.
    pub role: Role,
    /// Access is limited to completing password setup.
    pub password_change_required: bool,
    /// Every authentication path must reject a locked account.
    pub account_locked: bool,
    /// Legacy last-login timestamp.
    pub last_login: String,
}

/// Observable account-policy rejection.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    /// Caller no longer has a valid authenticated identity.
    #[error("Authentication required")]
    Unauthorized,
    /// The operation requires stronger authorization.
    #[error("Forbidden")]
    Forbidden,
    /// Password setup is incomplete.
    #[error("Password change required")]
    ResetRequired,
    /// An ordinary user cannot edit privileged account attributes.
    #[error("Permission denied")]
    Escalation,
    /// Administrative access must remain possible.
    #[error("Cannot remove the only administrator")]
    LastAdmin,
    /// Account deletion must be performed by another authorized account.
    #[error("You cannot delete your own account")]
    SelfDeletion,
}

impl Account {
    /// Authorize deletion without allowing the caller to remove its own identity.
    pub fn delete_account(&self, target: i64) -> Result<(), AccountError> {
        self.access_account(target, true)?;
        if self.identity.id == target {
            return Err(AccountError::SelfDeletion);
        }
        Ok(())
    }
    /// Reject revoked, missing or locked identities before authorization.
    pub fn authenticate(&self, identity: Identity) -> Result<(), AccountError> {
        if self.account_locked || self.identity != identity {
            return Err(AccountError::Unauthorized);
        }
        Ok(())
    }

    /// Determine a persisted permission without guessing from a role name.
    pub fn permits(&self, permission: Permission) -> bool {
        permission.granted_by(&self.role.permissions)
    }

    /// Whether this account can currently administer the installation.
    pub fn administers(&self) -> bool {
        !self.account_locked && self.permits(Permission::Administer)
    }

    /// Require completed password setup, which is enough to manage one's own API key and preferences.
    pub fn require_setup(&self) -> Result<(), AccountError> {
        if self.password_change_required {
            return Err(AccountError::ResetRequired);
        }
        Ok(())
    }

    /// Require completed password setup and the requested permission.
    pub fn require(&self, permission: Permission) -> Result<(), AccountError> {
        self.require_setup()?;
        if !self.permits(permission) {
            return Err(AccountError::Forbidden);
        }
        Ok(())
    }

    /// Authorize access to an account, independently of the request's method.
    pub fn access_account(&self, target: i64, write: bool) -> Result<(), AccountError> {
        self.require_setup()?;
        if write {
            self.require(Permission::Modify)?;
        }
        if self.identity.id != target && !self.permits(Permission::Administer) {
            return Err(AccountError::Forbidden);
        }
        Ok(())
    }
}

/// Identity fields without normalization or submitted values in diagnostics.
pub fn validation(username: &str, role: &str) -> crate::validation::Report {
    use crate::validation::{Code, Report};
    let mut report = Report::default();
    if username.is_empty() {
        report.reject("username", Code::Required, "No username provided");
    }
    if role.is_empty() {
        report.reject("role", Code::Required, "No role specified");
    }
    report
}

/// Reject a change that leaves no unlocked account able to administer the installation.
///
/// `remaining` counts such accounts after the change, inside its uncommitted transaction.
pub fn preserve_administrator(administered: bool, remaining: i64) -> Result<(), AccountError> {
    if administered && remaining == 0 {
        return Err(AccountError::LastAdmin);
    }
    Ok(())
}

/// Account edit after parsing, before policy and cryptographic validation.
pub struct Edit {
    /// Login name.
    pub username: String,
    /// Optional new password; empty preserves the existing hash on update.
    pub password: String,
    /// Persisted role slug.
    pub role: String,
    /// Require password setup at next access.
    pub password_change_required: bool,
    /// Block all authentication paths.
    pub account_locked: bool,
}

impl Account {
    /// Ordinary account editors cannot change privileged attributes.
    pub fn authorize_edit(&self, existing: &Account, edit: &Edit) -> Result<(), AccountError> {
        if !self.permits(Permission::Administer)
            && (edit.role != existing.role.slug
                || edit.account_locked != existing.account_locked
                || edit.password_change_required != existing.password_change_required)
        {
            return Err(AccountError::Escalation);
        }
        Ok(())
    }
}
