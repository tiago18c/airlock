use codama_errors::CodamaError;
use solana_pubkey::Pubkey;
use thiserror::Error;

/// Errors raised while walking a Codama IDL and building or parsing
/// instructions.
///
/// Upstream's [`CodamaError`] covers the tree itself: a link that leads
/// nowhere, a node of the wrong kind, bytes that are not in their encoding.
/// This adds what only running an IDL can meet.
#[derive(Debug, Error)]
pub enum DynamicError {
    #[error(transparent)]
    Codama(#[from] CodamaError),

    #[error("Unsupported node kind for this visitor: `{0}`")]
    UnsupportedNodeKind(String),

    #[error("A type nests more than {0} levels deep, or links to itself")]
    TypeTooDeep(usize),

    #[error("A type expands to more than {0} nodes")]
    TypeTooLarge(usize),

    #[error("An injected value nests more than {0} levels deep")]
    ProvidedValueTooDeep(usize),

    #[error("An injected value expands to more than {0} nodes")]
    ProvidedValueTooLarge(usize),

    #[error("Expected {expected}, got {actual}")]
    UnexpectedValue { expected: String, actual: String },

    #[error("Field `{field}`: {source}")]
    Field {
        field: String,
        source: Box<DynamicError>,
    },

    #[error("Cannot encode: {0}")]
    CannotEncode(String),

    #[error("Cannot decode: {0}")]
    CannotDecode(String),

    #[error("No codec for this type: {0}")]
    InvalidType(String),

    #[error("The enum {path} has no variant `{variant}`")]
    EnumVariantNotFound { variant: String, path: String },

    #[error("A value nests more than {0} levels deep")]
    ValueTooDeep(usize),

    #[error("The type or its bytes take too much work to read")]
    TooMuchWork,

    #[error("Missing required account: `{0}`")]
    AccountMissing(String),

    #[error("Missing required argument: `{0}`")]
    ArgumentMissing(String),

    #[error("Account `{name}` not found. Available accounts: {available}")]
    AccountNotFound { name: String, available: String },

    #[error("The data of the account {0} is needed and was not given")]
    AccountDataNotLoaded(Pubkey),

    #[error("The data of account `{0}` cannot be read: it has no account link")]
    AccountLinkMissing(String),

    #[error("Circular account dependency detected: {chain}")]
    CircularAccountDependency { chain: String },

    #[error("Failed to derive PDA: {0}")]
    FailedToDerivePda(String),

    #[error("Missing resolver for account value: `{0}`")]
    AccountResolverMissing(String),

    #[error("Value cannot be converted to an address: {0}")]
    UnexpectedAddressType(String),

    #[error("Omitted argument `{argument}` of instruction `{instruction}` has no default value")]
    DefaultValueMissing {
        argument: String,
        instruction: String,
    },

    #[error("Failed to encode argument `{argument}`: {message}")]
    FailedToEncodeArgument { argument: String, message: String },

    #[error("Invalid input for argument `{argument}`: expected {expected}")]
    InvalidArgumentInput { argument: String, expected: String },

    #[error("Failed to execute resolver `{0}`")]
    FailedToExecuteResolver(String),

    #[error("Discriminator field `{0}` not found")]
    DiscriminatorFieldNotFound(String),

    #[error("Discriminator field `{0}` has no default value")]
    DiscriminatorFieldHasNoDefaultValue(String),

    #[error("Instruction `{name}` not found. Available instructions: {available}")]
    InstructionNotFound { name: String, available: String },

    #[error("PDA `{name}` not found. Available PDAs: {available}")]
    PdaNotFound { name: String, available: String },
}

pub type DynamicResult<T> = Result<T, DynamicError>;
