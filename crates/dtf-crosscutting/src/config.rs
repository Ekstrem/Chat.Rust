//! Deployment-profile parsing shared by service executables.

use std::{env, error::Error, ffi::OsString, fmt, str::FromStr};

/// Environment variable used by [`DeploymentProfile::from_env`].
pub const DEPLOYMENT_PROFILE_ENV: &str = "DEPLOYMENT_PROFILE";

/// Supported deployment topologies, ordered from local to fully distributed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeploymentProfile {
    /// One process, one PostgreSQL database and an in-memory event bus.
    #[default]
    Single,
    /// One process with separate command and read PostgreSQL schemas.
    BudgetCqrs,
    /// Separate command and query deployments.
    Cqrs,
    /// Separate command, event-processing and query deployments.
    Ceqrs,
}

impl DeploymentProfile {
    /// Reads `DEPLOYMENT_PROFILE`, defaulting to `Single` when it is not set.
    ///
    /// Parsing is ASCII case-insensitive. `BudgetCqrs`, `budget-cqrs` and
    /// `budget_cqrs` are equivalent; surrounding whitespace is ignored.
    pub fn from_env() -> Result<Self, DeploymentProfileEnvError> {
        let Some(value) = env::var_os(DEPLOYMENT_PROFILE_ENV) else {
            return Ok(Self::Single);
        };
        let value = value
            .into_string()
            .map_err(DeploymentProfileEnvError::NonUnicode)?;
        value.parse().map_err(DeploymentProfileEnvError::Invalid)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "Single",
            Self::BudgetCqrs => "BudgetCqrs",
            Self::Cqrs => "Cqrs",
            Self::Ceqrs => "Ceqrs",
        }
    }
}

impl fmt::Display for DeploymentProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for DeploymentProfile {
    type Err = ParseDeploymentProfileError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "single" => Ok(Self::Single),
            "budgetcqrs" | "budget-cqrs" | "budget_cqrs" => Ok(Self::BudgetCqrs),
            "cqrs" => Ok(Self::Cqrs),
            "ceqrs" => Ok(Self::Ceqrs),
            _ => Err(ParseDeploymentProfileError {
                value: value.to_owned(),
            }),
        }
    }
}

/// Error returned when a profile string has no supported value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseDeploymentProfileError {
    value: String,
}

impl ParseDeploymentProfileError {
    pub fn value(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for ParseDeploymentProfileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid deployment profile {:?}; expected Single, BudgetCqrs, Cqrs or Ceqrs",
            self.value
        )
    }
}

impl Error for ParseDeploymentProfileError {}

/// Error returned while reading a deployment profile from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeploymentProfileEnvError {
    NonUnicode(OsString),
    Invalid(ParseDeploymentProfileError),
}

impl fmt::Display for DeploymentProfileEnvError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonUnicode(value) => write!(
                formatter,
                "{} is not valid Unicode: {:?}",
                DEPLOYMENT_PROFILE_ENV, value
            ),
            Self::Invalid(error) => error.fmt(formatter),
        }
    }
}

impl Error for DeploymentProfileEnvError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::NonUnicode(_) => None,
            Self::Invalid(error) => Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, ffi::OsString};

    use super::{DeploymentProfile, DEPLOYMENT_PROFILE_ENV};

    struct RestoreEnv {
        previous: Option<OsString>,
    }

    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            match self.previous.take() {
                Some(value) => env::set_var(DEPLOYMENT_PROFILE_ENV, value),
                None => env::remove_var(DEPLOYMENT_PROFILE_ENV),
            }
        }
    }

    #[test]
    fn parses_supported_profiles_case_insensitively() {
        let cases = [
            ("Single", DeploymentProfile::Single),
            ("BUDGETCQRS", DeploymentProfile::BudgetCqrs),
            ("budget-cqrs", DeploymentProfile::BudgetCqrs),
            ("budget_cqrs", DeploymentProfile::BudgetCqrs),
            ("cqrs", DeploymentProfile::Cqrs),
            (" CEQRS ", DeploymentProfile::Ceqrs),
        ];

        for (value, expected) in cases {
            assert_eq!(value.parse(), Ok(expected), "value: {value}");
            assert_eq!(expected.to_string(), expected.as_str());
        }
    }

    #[test]
    fn rejects_an_unknown_profile() {
        let error = "event-driven"
            .parse::<DeploymentProfile>()
            .expect_err("unknown profile must be rejected");

        assert_eq!(error.value(), "event-driven");
    }

    #[test]
    fn reads_environment_and_defaults_to_single_when_unset() {
        let _restore = RestoreEnv {
            previous: env::var_os(DEPLOYMENT_PROFILE_ENV),
        };

        env::remove_var(DEPLOYMENT_PROFILE_ENV);
        assert_eq!(DeploymentProfile::from_env(), Ok(DeploymentProfile::Single));

        env::set_var(DEPLOYMENT_PROFILE_ENV, "BudgetCqrs");
        assert_eq!(
            DeploymentProfile::from_env(),
            Ok(DeploymentProfile::BudgetCqrs)
        );

        env::set_var(DEPLOYMENT_PROFILE_ENV, "invalid");
        assert!(DeploymentProfile::from_env().is_err());
    }
}
