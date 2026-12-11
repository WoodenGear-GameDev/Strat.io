//! Авторизация и подпись токенов входа (`docs/network_and_meta.md` §3).

pub mod hmac;
pub mod join_token;

pub use hmac::{constant_time_eq, sign_hmac_sha256, verify_hmac_sha256, HMAC_SHA256_LEN};
pub use join_token::{
    encode_join_token, verify_and_decode_join_token, JoinTokenError, JoinTokenPayload,
};
