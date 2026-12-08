use serde::{Deserialize, Serialize};

macro_rules! typed_id {
    ($name:ident) => {
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, String> {
                let value = value.into();
                validate_identifier(stringify!($name), &value)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

typed_id!(CapabilityId);
typed_id!(WorkspaceId);
typed_id!(ProjectId);
typed_id!(AuthorizationEnvelopeId);
typed_id!(FailureEntryId);
typed_id!(CapabilityExecutionId);
typed_id!(VerificationRecordId);
typed_id!(CognitiveDemandId);

pub(crate) fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(format!("{label} must be 1-160 ASCII identifier characters"));
    }
    Ok(())
}

pub(crate) fn validate_nonempty_bounded(
    label: &str,
    value: &str,
    maximum: usize,
) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > maximum {
        return Err(format!("{label} must be 1-{maximum} characters"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerTier {
    #[default]
    None,
    Local,
    Luna,
    Terra,
    Sol,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskCategory {
    Ordinary,
    Health,
    Finance,
    Security,
    Legal,
    Emergency,
    Identity,
    Destructive,
    Communication,
    Privacy,
    Production,
    Custom(String),
}
