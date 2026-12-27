//! Explicit, idempotent application data migrations run before services.
use crate::{ServiceConfig, ServiceSpec, SpecError};
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MigrationSpec {
    service: ServiceSpec,
    timeout_seconds: u32,
}
impl MigrationSpec {
    pub fn new(name: impl Into<String>, program: impl Into<String>) -> Self {
        Self {
            service: ServiceSpec::once(name, program),
            timeout_seconds: 300,
        }
    }
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.service = self.service.arg(arg);
        self
    }
    pub fn timeout(mut self, seconds: u32) -> Self {
        self.timeout_seconds = seconds;
        self
    }
    pub fn service(&self) -> &ServiceSpec {
        &self.service
    }
    pub fn timeout_seconds(&self) -> u32 {
        self.timeout_seconds
    }
    pub fn validate(&self) -> Result<(), SpecError> {
        ServiceConfig::new([self.service.clone()]).validate()?;
        if self.timeout_seconds == 0 {
            return Err(SpecError::new("migration timeout must be positive"));
        }
        Ok(())
    }
    pub fn render(&self) -> Result<String, SpecError> {
        self.validate()?;
        let mut line = format!(
            "{} {} {}",
            self.service.name(),
            self.timeout_seconds,
            self.service.program()
        );
        for arg in self.service.arguments() {
            line.push(' ');
            line.push_str(arg);
        }
        line.push('\n');
        Ok(line)
    }
    pub fn parse(line: &str) -> Result<Self, SpecError> {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.len() < 3 {
            return Err(SpecError::new("invalid migration line"));
        }
        let mut migration = Self::new(fields[0], fields[2]).timeout(
            fields[1]
                .parse()
                .map_err(|_| SpecError::new("invalid migration timeout"))?,
        );
        for arg in &fields[3..] {
            migration = migration.arg(*arg);
        }
        migration.validate()?;
        Ok(migration)
    }
}
