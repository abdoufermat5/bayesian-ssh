//! Response error body and the error code vocabulary.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Body of every non-2xx response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// 400
    InvalidRequest,
    /// 401: missing, expired or unknown token.
    Unauthorized,
    /// 403: authenticated, but not allowed (role, removed member, revoked device).
    Forbidden,
    /// 404
    NotFound,
    /// 409: optimistic-concurrency or uniqueness conflict.
    Conflict,
    /// 402: the team has no free seat for this invite.
    SeatLimit,
    /// 422: a signature or key failed verification.
    InvalidSignature,
    /// 409: a push used an old `key_version` after a member was removed;
    /// an admin must post a new key version first.
    RotationRequired,
    /// 409: an audit batch doesn't continue the device's hash chain.
    AuditChainBroken,
    /// 426
    ClientTooOld,
    /// 429
    RateLimited,
    /// 500
    Internal,
    /// 402: the team is read-only. It has more members than the free seats
    /// and no active subscription: pulls work, changes don't.
    PaymentRequired,
    /// 403: the server needs proof that the caller owns `email`: request a
    /// code with `POST /v1/accounts/email-code` and resend with `email_code`.
    EmailVerificationRequired,
    /// 403: the `email_code` is wrong, expired, already used, or was tried
    /// too often. Request a new one.
    InvalidEmailCode,
    /// 403: the team's audit storage is full. The upload stored nothing: the
    /// client keeps its events queued and tells the user. An admin raises the
    /// limit on the server (or the operator does); the next upload goes through.
    AuditQuotaExceeded,
    /// A code this client doesn't know (sent by a newer server).
    #[serde(other)]
    Unknown,
}

impl ErrorCode {
    /// Wire `snake_case` name of this error code.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::Unauthorized => "unauthorized",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::Conflict => "conflict",
            Self::SeatLimit => "seat_limit",
            Self::InvalidSignature => "invalid_signature",
            Self::RotationRequired => "rotation_required",
            Self::AuditChainBroken => "audit_chain_broken",
            Self::ClientTooOld => "client_too_old",
            Self::RateLimited => "rate_limited",
            Self::Internal => "internal",
            Self::PaymentRequired => "payment_required",
            Self::EmailVerificationRequired => "email_verification_required",
            Self::InvalidEmailCode => "invalid_email_code",
            Self::AuditQuotaExceeded => "audit_quota_exceeded",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
