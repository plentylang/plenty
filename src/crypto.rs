//! Native primitives behind `std.crypto`: RustCrypto digests/HMAC, BLAKE3, and ring
//! authenticated encryption, signatures, RSA/P-256 keys, key exchange and
//! derivation. The public API, range validation and error policy live in
//! `std.crypto` and `std.bytes`.
use crate::{op::Ty, sum};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CryptoOp {
    New,
    NewKeyed,
    Update,
    UpdateText,
    Finish,
    Verify,
    Equal,
    NewDeriveKey = 7,
    AesSeal = 8,
    AesOpen = 9,
    ChaChaSeal = 10,
    ChaChaOpen = 11,
    EdPublic = 12,
    EdSign = 13,
    EdVerify = 14,
    Hkdf = 15,
    XNew = 16,
    XPublic = 17,
    XAgree = 18,
    // RSA and P-256 keys: opcodes 340..349.
    KeyNew = 40,
    RsaLoad = 41,
    P256Load = 42,
    KeySize = 43,
    KeyPublic = 44,
    KeySign = 45,
    RsaVerify = 46,
    P256Verify = 47,
    P256Check = 48,
    // PBKDF2 takes the opcodes left at the end of each block.
    Pbkdf2New = 19,
    Pbkdf2Step = 49,
}

impl CryptoOp {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "__crypto_new" => Self::New,
            "__crypto_new_keyed" => Self::NewKeyed,
            "__crypto_update" => Self::Update,
            "__crypto_update_text" => Self::UpdateText,
            "__crypto_finish" => Self::Finish,
            "__crypto_verify" => Self::Verify,
            "__crypto_equal" => Self::Equal,
            "__crypto_aes_seal" => Self::AesSeal,
            "__crypto_aes_open" => Self::AesOpen,
            "__crypto_chacha_seal" => Self::ChaChaSeal,
            "__crypto_chacha_open" => Self::ChaChaOpen,
            "__crypto_ed_public" => Self::EdPublic,
            "__crypto_ed_sign" => Self::EdSign,
            "__crypto_ed_verify" => Self::EdVerify,
            "__crypto_hkdf" => Self::Hkdf,
            "__crypto_x_new" => Self::XNew,
            "__crypto_x_public" => Self::XPublic,
            "__crypto_x_agree" => Self::XAgree,
            "__crypto_new_derive_key" => Self::NewDeriveKey,
            "__crypto_key_new" => Self::KeyNew,
            "__crypto_rsa_load" => Self::RsaLoad,
            "__crypto_p256_load" => Self::P256Load,
            "__crypto_key_size" => Self::KeySize,
            "__crypto_key_public" => Self::KeyPublic,
            "__crypto_key_sign" => Self::KeySign,
            "__crypto_rsa_verify" => Self::RsaVerify,
            "__crypto_p256_verify" => Self::P256Verify,
            "__crypto_p256_check" => Self::P256Check,
            "__crypto_pbkdf2_new" => Self::Pbkdf2New,
            "__crypto_pbkdf2_step" => Self::Pbkdf2Step,
            _ => return None,
        })
    }

    /// Handles, states and outputs are byte storage; read-only inputs
    /// (keys, messages, signatures) are `&[u8]` views (B90).
    pub fn signature(self) -> (Vec<Ty>, Ty) {
        let storage = || Ty::ByteStorage;
        let view = crate::bytes::byte_view;
        let state = || sum::result(storage(), sum::alloc_error());
        match self {
            Self::New => (vec![Ty::U8], state()),
            Self::NewDeriveKey => (vec![crate::frontend::text_view()], state()),
            Self::NewKeyed => (vec![Ty::U8, view()], state()),
            // False once the state has finished.
            Self::Update => (vec![storage(), view()], Ty::Bool),
            Self::UpdateText => (vec![storage(), crate::frontend::text_view()], Ty::Bool),
            Self::Finish => (vec![storage(), storage(), Ty::I64], Ty::Bool),
            // 1 for a match, 0 for a mismatch, -1 once finished.
            Self::Verify => (vec![storage(), view()], Ty::I64),
            Self::Equal => (vec![view(), view()], Ty::Bool),
            Self::AesSeal | Self::AesOpen | Self::ChaChaSeal | Self::ChaChaOpen | Self::Hkdf => {
                (vec![view(), view(), view(), storage()], Ty::I64)
            }
            Self::EdPublic => (vec![view(), storage()], Ty::I64),
            Self::XPublic => (vec![storage(), storage()], Ty::I64),
            Self::EdSign => (vec![view(), view(), storage()], Ty::I64),
            Self::EdVerify => (vec![view(), view(), view()], Ty::I64),
            Self::XAgree => (vec![storage(), view(), storage()], Ty::I64),
            Self::XNew | Self::KeyNew => (vec![], state()),
            Self::RsaLoad | Self::P256Load => (vec![storage(), view()], Ty::I64),
            Self::KeyPublic => (vec![storage(), storage()], Ty::I64),
            // Selector 0 is the public key's length, 1 the signature's.
            Self::KeySize => (vec![storage(), Ty::I64], Ty::I64),
            // The I64 is the RSA scheme; P-256 ignores it.
            Self::KeySign => (vec![storage(), Ty::I64, view(), storage()], Ty::I64),
            Self::RsaVerify => (vec![view(), Ty::I64, view(), view()], Ty::I64),
            Self::P256Verify => (vec![view(), view(), view()], Ty::I64),
            Self::P256Check => (vec![view()], Ty::I64),
            Self::Pbkdf2New => (vec![view()], state()),
            // The state, salt, iterations and output; true once complete.
            Self::Pbkdf2Step => (vec![storage(), view(), Ty::I64, storage()], Ty::Bool),
        }
    }

    /// Operands the primitive writes through: mutable state and output buffers.
    pub fn exclusive(self, operand: usize) -> bool {
        match self {
            Self::New
            | Self::NewKeyed
            | Self::Equal
            | Self::EdVerify
            | Self::XNew
            | Self::NewDeriveKey
            | Self::KeyNew
            | Self::KeySize
            | Self::RsaVerify
            | Self::P256Verify
            | Self::P256Check
            | Self::Pbkdf2New => false,
            Self::Pbkdf2Step => operand == 0 || operand == 3,
            Self::RsaLoad | Self::P256Load => operand == 0,
            Self::KeyPublic => operand == 1,
            Self::KeySign => operand == 3,
            Self::AesSeal | Self::AesOpen | Self::ChaChaSeal | Self::ChaChaOpen | Self::Hkdf => {
                operand == 3
            }
            Self::EdPublic | Self::XPublic => operand == 1,
            Self::EdSign => operand == 2,
            Self::XAgree => operand == 0 || operand == 2,
            Self::Finish => operand <= 1,
            Self::Update | Self::UpdateText | Self::Verify => operand == 0,
        }
    }

    pub fn opcode(self) -> i64 {
        300 + self as i64
    }
}
