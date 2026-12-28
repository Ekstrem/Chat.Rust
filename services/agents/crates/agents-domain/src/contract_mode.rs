use std::{env::VarError, error::Error, fmt};

pub const CHAT_CONTRACT_MODE_ENV: &str = "CHAT_CONTRACT_MODE";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AgentsContractMode {
    #[default]
    Split,
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentsContractModeError {
    InvalidValue(String),
    NonUnicode,
}

impl fmt::Display for AgentsContractModeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidValue(value) => write!(
                formatter,
                "{CHAT_CONTRACT_MODE_ENV} must be exactly 'split' or 'legacy'; got {value:?}"
            ),
            Self::NonUnicode => write!(
                formatter,
                "{CHAT_CONTRACT_MODE_ENV} must be Unicode and exactly 'split' or 'legacy'"
            ),
        }
    }
}

impl Error for AgentsContractModeError {}

impl AgentsContractMode {
    pub fn parse(value: &str) -> Result<Self, AgentsContractModeError> {
        match value {
            "split" => Ok(Self::Split),
            "legacy" => Ok(Self::Legacy),
            _ => Err(AgentsContractModeError::InvalidValue(value.to_owned())),
        }
    }

    pub fn from_env() -> Result<Self, AgentsContractModeError> {
        Self::from_env_value(std::env::var(CHAT_CONTRACT_MODE_ENV))
    }

    fn from_env_value(value: Result<String, VarError>) -> Result<Self, AgentsContractModeError> {
        match value {
            Ok(value) => Self::parse(&value),
            Err(VarError::NotPresent) => Ok(Self::Split),
            Err(VarError::NotUnicode(_)) => Err(AgentsContractModeError::NonUnicode),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn from_env_defaults_to_split_and_fails_closed() {
        assert_eq!(
            AgentsContractMode::from_env_value(Err(VarError::NotPresent)),
            Ok(AgentsContractMode::Split)
        );
        assert_eq!(
            AgentsContractMode::from_env_value(Ok("legacy".to_owned())),
            Ok(AgentsContractMode::Legacy)
        );
        assert!(AgentsContractMode::from_env_value(Ok("Legacy".to_owned())).is_err());
        assert_eq!(
            AgentsContractMode::from_env_value(Err(VarError::NotUnicode(OsString::from(
                "not Unicode"
            )))),
            Err(AgentsContractModeError::NonUnicode)
        );
    }
}
