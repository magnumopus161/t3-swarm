use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::CoreError;
use crate::v2_domain::CustomStageSpec;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainPackError {
    #[error("Domain pack validation failed: {0}")]
    ValidationFailed(String),

    #[error("Domain pack serialization error: {0}")]
    SerializationError(String),

    #[error("TOML parse error at line {line}: {message}")]
    TomlParseError { line: usize, message: String },
}

impl From<DomainPackError> for CoreError {
    fn from(err: DomainPackError) -> Self {
        Self::InvalidArgument(err.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerifierTier {
    HardFormal,
    EmpiricalTool,
    ProbabilisticAdversarial,
}

impl VerifierTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HardFormal => "hard_formal",
            Self::EmpiricalTool => "empirical_tool",
            Self::ProbabilisticAdversarial => "probabilistic_adversarial",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "hard_formal" => Some(Self::HardFormal),
            "empirical_tool" => Some(Self::EmpiricalTool),
            "probabilistic_adversarial" => Some(Self::ProbabilisticAdversarial),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    Tier0,
    Tier1,
    Tier2,
}

impl RiskTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Tier0 => "tier0",
            Self::Tier1 => "tier1",
            Self::Tier2 => "tier2",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tier0" => Some(Self::Tier0),
            "tier1" => Some(Self::Tier1),
            "tier2" => Some(Self::Tier2),
            _ => None,
        }
    }

    pub fn level(&self) -> u8 {
        match self {
            Self::Tier0 => 0,
            Self::Tier1 => 1,
            Self::Tier2 => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactSpec {
    pub artifact_key: String,
    pub kind: String,
    pub description: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoleSpec {
    pub role_id: String,
    pub profile_id: String,
    pub member_role: String,
    pub description: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StageSpec {
    pub stage: String,
    pub name: String,
    pub risk_tier: RiskTier,
    pub requires_human_approval: bool,
    pub requires_sprt: bool,
    pub requires_conformal: bool,
    pub verifier_tier: VerifierTier,
    pub required_artifacts: Vec<String>,
    pub verifier_cmd_template: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct McpBindingSpec {
    pub binding_id: String,
    pub tool_name: String,
    pub stage: String,
    pub purpose: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DomainPack {
    pub pack_id: String,
    pub name: String,
    pub domain: String,
    pub version: String,
    pub description: String,
    pub keywords: Vec<String>,
    pub synthesized: bool,
    pub default_risk_tier: RiskTier,
    pub verifier_tier: VerifierTier,
    pub rubric: Vec<String>,
    pub artifacts: Vec<ArtifactSpec>,
    pub roles: Vec<RoleSpec>,
    pub stages: Vec<StageSpec>,
    pub mcp_bindings: Vec<McpBindingSpec>,
}

impl DomainPack {
    /// Factory persists the stage key, name, and human approval flag. Statistical
    /// checks and artifact requirements remain part of the coordinator's rubric.
    pub fn to_custom_stage_specs(&self) -> Vec<CustomStageSpec> {
        self.stages
            .iter()
            .map(|s| CustomStageSpec {
                stage: s.stage.clone(),
                name: s.name.clone(),
                requires_human_approval: s.requires_human_approval,
            })
            .collect()
    }

    pub fn validate(&self) -> Result<(), DomainPackError> {
        require_non_empty("pack_id", &self.pack_id)?;
        require_non_empty("name", &self.name)?;
        require_non_empty("domain", &self.domain)?;
        require_non_empty("version", &self.version)?;

        if self.artifacts.is_empty() {
            return Err(DomainPackError::ValidationFailed(
                "artifacts must not be empty".to_string(),
            ));
        }
        if self.roles.is_empty() {
            return Err(DomainPackError::ValidationFailed(
                "roles must not be empty".to_string(),
            ));
        }
        if self.stages.is_empty() {
            return Err(DomainPackError::ValidationFailed(
                "stages must not be empty".to_string(),
            ));
        }
        if self.rubric.is_empty() {
            return Err(DomainPackError::ValidationFailed(
                "rubric must not be empty".to_string(),
            ));
        }
        for (idx, item) in self.rubric.iter().enumerate() {
            if item.trim().is_empty() {
                return Err(DomainPackError::ValidationFailed(format!(
                    "rubric[{idx}] must not be empty"
                )));
            }
        }

        let mut artifact_keys = HashSet::new();
        for (idx, artifact) in self.artifacts.iter().enumerate() {
            require_non_empty(&format!("artifacts[{idx}].artifact_key"), &artifact.artifact_key)?;
            require_non_empty(&format!("artifacts[{idx}].kind"), &artifact.kind)?;
            require_non_empty(&format!("artifacts[{idx}].description"), &artifact.description)?;
            if !artifact_keys.insert(artifact.artifact_key.as_str()) {
                return Err(DomainPackError::ValidationFailed(format!(
                    "duplicate artifact_key '{}'",
                    artifact.artifact_key
                )));
            }
        }

        let mut role_ids = HashSet::new();
        for (idx, role) in self.roles.iter().enumerate() {
            require_non_empty(&format!("roles[{idx}].role_id"), &role.role_id)?;
            require_non_empty(&format!("roles[{idx}].profile_id"), &role.profile_id)?;
            require_non_empty(&format!("roles[{idx}].member_role"), &role.member_role)?;
            require_non_empty(&format!("roles[{idx}].description"), &role.description)?;
            if !role_ids.insert(role.role_id.as_str()) {
                return Err(DomainPackError::ValidationFailed(format!(
                    "duplicate role_id '{}'",
                    role.role_id
                )));
            }
        }

        let mut stage_ids = HashSet::new();
        for (idx, stage) in self.stages.iter().enumerate() {
            require_non_empty(&format!("stages[{idx}].stage"), &stage.stage)?;
            require_non_empty(&format!("stages[{idx}].name"), &stage.name)?;
            if !stage_ids.insert(stage.stage.as_str()) {
                return Err(DomainPackError::ValidationFailed(format!(
                    "duplicate stage '{}'",
                    stage.stage
                )));
            }
            if stage.risk_tier == RiskTier::Tier2
                && (!stage.requires_human_approval || !stage.requires_conformal || !stage.requires_sprt)
            {
                return Err(DomainPackError::ValidationFailed(format!(
                    "stage '{}' is risk tier2 and must set requires_human_approval = true, requires_conformal = true, and requires_sprt = true",
                    stage.stage
                )));
            }
            if stage.risk_tier == RiskTier::Tier1 && !stage.requires_sprt {
                return Err(DomainPackError::ValidationFailed(format!(
                    "stage '{}' is risk tier1 and must set requires_sprt = true",
                    stage.stage
                )));
            }
        }

        let mut binding_ids = HashSet::new();
        for (idx, binding) in self.mcp_bindings.iter().enumerate() {
            require_non_empty(&format!("mcp_bindings[{idx}].binding_id"), &binding.binding_id)?;
            require_non_empty(&format!("mcp_bindings[{idx}].tool_name"), &binding.tool_name)?;
            require_non_empty(&format!("mcp_bindings[{idx}].stage"), &binding.stage)?;
            require_non_empty(&format!("mcp_bindings[{idx}].purpose"), &binding.purpose)?;
            if !binding_ids.insert(binding.binding_id.as_str()) {
                return Err(DomainPackError::ValidationFailed(format!(
                    "duplicate binding_id '{}'",
                    binding.binding_id
                )));
            }
        }

        Ok(())
    }

    pub fn to_json(&self) -> Result<String, DomainPackError> {
        serde_json::to_string_pretty(self)
            .map_err(|e| DomainPackError::SerializationError(e.to_string()))
    }

    pub fn from_json(raw: &str) -> Result<Self, DomainPackError> {
        let pack: Self = serde_json::from_str(raw)
            .map_err(|e| DomainPackError::SerializationError(e.to_string()))?;
        pack.validate()?;
        Ok(pack)
    }

    pub fn to_toml(&self) -> Result<String, DomainPackError> {
        let mut out = String::new();

        push_toml_str(&mut out, "pack_id", &self.pack_id);
        push_toml_str(&mut out, "name", &self.name);
        push_toml_str(&mut out, "domain", &self.domain);
        push_toml_str(&mut out, "version", &self.version);
        push_toml_str(&mut out, "description", &self.description);
        push_toml_str_array(&mut out, "keywords", &self.keywords);
        push_toml_bool(&mut out, "synthesized", self.synthesized);
        push_toml_str(&mut out, "default_risk_tier", self.default_risk_tier.as_str());
        push_toml_str(&mut out, "verifier_tier", self.verifier_tier.as_str());
        push_toml_str_array(&mut out, "rubric", &self.rubric);

        for artifact in &self.artifacts {
            out.push_str("\n[[artifacts]]\n");
            push_toml_str(&mut out, "artifact_key", &artifact.artifact_key);
            push_toml_str(&mut out, "kind", &artifact.kind);
            push_toml_str(&mut out, "description", &artifact.description);
            push_toml_bool(&mut out, "required", artifact.required);
        }

        for role in &self.roles {
            out.push_str("\n[[roles]]\n");
            push_toml_str(&mut out, "role_id", &role.role_id);
            push_toml_str(&mut out, "profile_id", &role.profile_id);
            push_toml_str(&mut out, "member_role", &role.member_role);
            push_toml_str(&mut out, "description", &role.description);
            push_toml_bool(&mut out, "required", role.required);
        }

        for stage in &self.stages {
            out.push_str("\n[[stages]]\n");
            push_toml_str(&mut out, "stage", &stage.stage);
            push_toml_str(&mut out, "name", &stage.name);
            push_toml_str(&mut out, "risk_tier", stage.risk_tier.as_str());
            push_toml_bool(
                &mut out,
                "requires_human_approval",
                stage.requires_human_approval,
            );
            push_toml_bool(&mut out, "requires_sprt", stage.requires_sprt);
            push_toml_bool(&mut out, "requires_conformal", stage.requires_conformal);
            push_toml_str(&mut out, "verifier_tier", stage.verifier_tier.as_str());
            push_toml_str_array(&mut out, "required_artifacts", &stage.required_artifacts);
            if let Some(cmd) = &stage.verifier_cmd_template {
                push_toml_str(&mut out, "verifier_cmd_template", cmd);
            }
        }

        for binding in &self.mcp_bindings {
            out.push_str("\n[[mcp_bindings]]\n");
            push_toml_str(&mut out, "binding_id", &binding.binding_id);
            push_toml_str(&mut out, "tool_name", &binding.tool_name);
            push_toml_str(&mut out, "stage", &binding.stage);
            push_toml_str(&mut out, "purpose", &binding.purpose);
            push_toml_bool(&mut out, "required", binding.required);
        }

        Ok(out)
    }

    pub fn from_toml(raw: &str) -> Result<Self, DomainPackError> {
        let pack = parse_domain_pack_toml(raw)?;
        pack.validate()?;
        Ok(pack)
    }
}

fn require_non_empty(field: &str, value: &str) -> Result<(), DomainPackError> {
    if value.trim().is_empty() {
        return Err(DomainPackError::ValidationFailed(format!(
            "{field} must not be empty"
        )));
    }
    Ok(())
}

fn escape_toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{007f}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

fn push_toml_str(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push_str(" = \"");
    out.push_str(&escape_toml_string(value));
    out.push_str("\"\n");
}

fn push_toml_bool(out: &mut String, key: &str, value: bool) {
    out.push_str(key);
    out.push_str(" = ");
    out.push_str(if value { "true\n" } else { "false\n" });
}

fn push_toml_str_array(out: &mut String, key: &str, values: &[String]) {
    out.push_str(key);
    out.push_str(" = [");
    for (idx, val) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push('"');
        out.push_str(&escape_toml_string(val));
        out.push('"');
    }
    out.push_str("]\n");
}

#[derive(Debug)]
enum TomlValue {
    Str(String),
    Bool(bool),
    StrArray(Vec<String>),
}

impl TomlValue {
    fn into_string(self, key: &str, line: usize) -> Result<String, DomainPackError> {
        match self {
            Self::Str(s) => Ok(s),
            _ => Err(toml_err(line, format!("expected string value for '{key}'"))),
        }
    }

    fn into_bool(self, key: &str, line: usize) -> Result<bool, DomainPackError> {
        match self {
            Self::Bool(b) => Ok(b),
            _ => Err(toml_err(line, format!("expected boolean value for '{key}'"))),
        }
    }

    fn into_str_array(self, key: &str, line: usize) -> Result<Vec<String>, DomainPackError> {
        match self {
            Self::StrArray(items) => Ok(items),
            _ => Err(toml_err(
                line,
                format!("expected string array value for '{key}'"),
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TomlSection {
    Root,
    Artifacts,
    Roles,
    Stages,
    McpBindings,
}

#[derive(Default)]
struct ArtifactBuilder {
    start_line: usize,
    artifact_key: Option<String>,
    kind: Option<String>,
    description: Option<String>,
    required: Option<bool>,
}

impl ArtifactBuilder {
    fn build(self) -> Result<ArtifactSpec, DomainPackError> {
        Ok(ArtifactSpec {
            artifact_key: req_field(self.artifact_key, "artifacts.artifact_key", self.start_line)?,
            kind: req_field(self.kind, "artifacts.kind", self.start_line)?,
            description: req_field(self.description, "artifacts.description", self.start_line)?,
            required: req_field(self.required, "artifacts.required", self.start_line)?,
        })
    }
}

#[derive(Default)]
struct RoleBuilder {
    start_line: usize,
    role_id: Option<String>,
    profile_id: Option<String>,
    member_role: Option<String>,
    description: Option<String>,
    required: Option<bool>,
}

impl RoleBuilder {
    fn build(self) -> Result<RoleSpec, DomainPackError> {
        Ok(RoleSpec {
            role_id: req_field(self.role_id, "roles.role_id", self.start_line)?,
            profile_id: req_field(self.profile_id, "roles.profile_id", self.start_line)?,
            member_role: req_field(self.member_role, "roles.member_role", self.start_line)?,
            description: req_field(self.description, "roles.description", self.start_line)?,
            required: req_field(self.required, "roles.required", self.start_line)?,
        })
    }
}

#[derive(Default)]
struct StageBuilder {
    start_line: usize,
    stage: Option<String>,
    name: Option<String>,
    risk_tier: Option<RiskTier>,
    requires_human_approval: Option<bool>,
    requires_sprt: Option<bool>,
    requires_conformal: Option<bool>,
    verifier_tier: Option<VerifierTier>,
    required_artifacts: Option<Vec<String>>,
    verifier_cmd_template: Option<String>,
}

impl StageBuilder {
    fn build(self) -> Result<StageSpec, DomainPackError> {
        Ok(StageSpec {
            stage: req_field(self.stage, "stages.stage", self.start_line)?,
            name: req_field(self.name, "stages.name", self.start_line)?,
            risk_tier: req_field(self.risk_tier, "stages.risk_tier", self.start_line)?,
            requires_human_approval: req_field(
                self.requires_human_approval,
                "stages.requires_human_approval",
                self.start_line,
            )?,
            requires_sprt: req_field(
                self.requires_sprt,
                "stages.requires_sprt",
                self.start_line,
            )?,
            requires_conformal: req_field(
                self.requires_conformal,
                "stages.requires_conformal",
                self.start_line,
            )?,
            verifier_tier: req_field(
                self.verifier_tier,
                "stages.verifier_tier",
                self.start_line,
            )?,
            required_artifacts: self.required_artifacts.unwrap_or_default(),
            verifier_cmd_template: self.verifier_cmd_template,
        })
    }
}

#[derive(Default)]
struct McpBindingBuilder {
    start_line: usize,
    binding_id: Option<String>,
    tool_name: Option<String>,
    stage: Option<String>,
    purpose: Option<String>,
    required: Option<bool>,
}

impl McpBindingBuilder {
    fn build(self) -> Result<McpBindingSpec, DomainPackError> {
        Ok(McpBindingSpec {
            binding_id: req_field(
                self.binding_id,
                "mcp_bindings.binding_id",
                self.start_line,
            )?,
            tool_name: req_field(self.tool_name, "mcp_bindings.tool_name", self.start_line)?,
            stage: req_field(self.stage, "mcp_bindings.stage", self.start_line)?,
            purpose: req_field(self.purpose, "mcp_bindings.purpose", self.start_line)?,
            required: req_field(self.required, "mcp_bindings.required", self.start_line)?,
        })
    }
}

fn toml_err(line: usize, message: impl Into<String>) -> DomainPackError {
    DomainPackError::TomlParseError {
        line,
        message: message.into(),
    }
}

fn req_field<T>(opt: Option<T>, field: &str, line: usize) -> Result<T, DomainPackError> {
    opt.ok_or_else(|| toml_err(line, format!("missing required key '{field}'")))
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (byte_idx, ch) in line.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        } else if ch == '#' {
            return &line[..byte_idx];
        }
    }
    line
}

fn update_bracket_depth(segment: &str, mut depth: i32, line: usize) -> Result<i32, DomainPackError> {
    let mut in_string = false;
    let mut escaped = false;
    for ch in segment.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
        } else if ch == '"' {
            in_string = true;
        } else if ch == '[' {
            depth += 1;
        } else if ch == ']' {
            depth -= 1;
            if depth < 0 {
                return Err(toml_err(line, "unexpected ']'"));
            }
        }
    }
    Ok(depth)
}

fn parse_unicode_escape(
    chars: &mut std::str::CharIndices<'_>,
    digits: usize,
    line: usize,
) -> Result<char, DomainPackError> {
    let mut code: u32 = 0;
    for _ in 0..digits {
        let (_, hex) = chars
            .next()
            .ok_or_else(|| toml_err(line, "incomplete unicode escape sequence"))?;
        let val = hex
            .to_digit(16)
            .ok_or_else(|| toml_err(line, format!("invalid hex digit '{hex}' in unicode escape")))?;
        code = (code << 4) | val;
    }
    char::from_u32(code).ok_or_else(|| {
        toml_err(
            line,
            format!("invalid unicode scalar value U+{code:04X}"),
        )
    })
}

fn parse_toml_string(input: &str, line: usize) -> Result<(String, &str), DomainPackError> {
    if !input.starts_with('"') {
        return Err(toml_err(line, "expected '\"' to start string literal"));
    }
    let inner = &input[1..];
    let mut out = String::new();
    let mut chars = inner.char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => {
                let rest = &inner[idx + 1..];
                return Ok((out, rest));
            }
            '\n' | '\r' => {
                return Err(toml_err(line, "newline inside basic string literal"));
            }
            '\\' => {
                let (_, esc) = chars
                    .next()
                    .ok_or_else(|| toml_err(line, "unterminated escape sequence"))?;
                match esc {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000c}'),
                    'u' => out.push(parse_unicode_escape(&mut chars, 4, line)?),
                    'U' => out.push(parse_unicode_escape(&mut chars, 8, line)?),
                    other => {
                        return Err(toml_err(
                            line,
                            format!("invalid escape sequence '\\{other}'"),
                        ));
                    }
                }
            }
            other => out.push(other),
        }
    }
    Err(toml_err(line, "unterminated string literal"))
}

fn skip_ws_counting_lines<'a>(mut s: &'a str, line: &mut usize) -> &'a str {
    while let Some(ch) = s.chars().next() {
        if ch == '\n' {
            *line += 1;
            s = &s[1..];
        } else if ch.is_whitespace() {
            s = &s[ch.len_utf8()..];
        } else {
            break;
        }
    }
    s
}

fn parse_toml_str_array(input: &str, start_line: usize) -> Result<Vec<String>, DomainPackError> {
    let mut line = start_line;
    let mut rest = input
        .strip_prefix('[')
        .ok_or_else(|| toml_err(start_line, "expected '[' to start array"))?;
    let mut items = Vec::new();
    loop {
        rest = skip_ws_counting_lines(rest, &mut line);
        if let Some(after) = rest.strip_prefix(']') {
            if !after.trim().is_empty() {
                return Err(toml_err(line, format!("unexpected trailing text '{after}'")));
            }
            return Ok(items);
        }
        if !rest.starts_with('"') {
            return Err(toml_err(line, "expected string element or ']' in array"));
        }
        let (value, after_str) = parse_toml_string(rest, line)?;
        items.push(value);
        rest = skip_ws_counting_lines(after_str, &mut line);
        if let Some(after_comma) = rest.strip_prefix(',') {
            rest = after_comma;
        } else if let Some(after_end) = rest.strip_prefix(']') {
            if !after_end.trim().is_empty() {
                return Err(toml_err(line, format!("unexpected trailing text '{after_end}'")));
            }
            return Ok(items);
        } else {
            return Err(toml_err(line, "expected ',' or ']' after array element"));
        }
    }
}

fn parse_toml_value(raw: &str, start_line: usize) -> Result<TomlValue, DomainPackError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(toml_err(start_line, "missing value after '='"));
    }
    if trimmed.starts_with('"') {
        let (value, rest) = parse_toml_string(trimmed, start_line)?;
        if !rest.trim().is_empty() {
            return Err(toml_err(
                start_line,
                format!("unexpected trailing text '{rest}' after string"),
            ));
        }
        return Ok(TomlValue::Str(value));
    }
    if trimmed.starts_with('[') {
        let items = parse_toml_str_array(trimmed, start_line)?;
        return Ok(TomlValue::StrArray(items));
    }
    match trimmed {
        "true" => Ok(TomlValue::Bool(true)),
        "false" => Ok(TomlValue::Bool(false)),
        other => Err(toml_err(
            start_line,
            format!("unsupported or malformed value '{other}'"),
        )),
    }
}

fn is_valid_toml_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn parse_domain_pack_toml(raw: &str) -> Result<DomainPack, DomainPackError> {
    let mut section = TomlSection::Root;
    let mut seen_keys: HashSet<String> = HashSet::new();

    let mut pack_id: Option<String> = None;
    let mut name: Option<String> = None;
    let mut domain: Option<String> = None;
    let mut version: Option<String> = None;
    let mut description: Option<String> = None;
    let mut keywords: Option<Vec<String>> = None;
    let mut synthesized: Option<bool> = None;
    let mut default_risk_tier: Option<RiskTier> = None;
    let mut verifier_tier: Option<VerifierTier> = None;
    let mut rubric: Option<Vec<String>> = None;

    let mut artifacts: Vec<ArtifactSpec> = Vec::new();
    let mut roles: Vec<RoleSpec> = Vec::new();
    let mut stages: Vec<StageSpec> = Vec::new();
    let mut mcp_bindings: Vec<McpBindingSpec> = Vec::new();

    let mut cur_artifact: Option<ArtifactBuilder> = None;
    let mut cur_role: Option<RoleBuilder> = None;
    let mut cur_stage: Option<StageBuilder> = None;
    let mut cur_binding: Option<McpBindingBuilder> = None;

    let lines: Vec<&str> = raw.lines().collect();
    let mut idx = 0;

    let flush_current = |section: TomlSection,
                         cur_artifact: &mut Option<ArtifactBuilder>,
                         cur_role: &mut Option<RoleBuilder>,
                         cur_stage: &mut Option<StageBuilder>,
                         cur_binding: &mut Option<McpBindingBuilder>,
                         artifacts: &mut Vec<ArtifactSpec>,
                         roles: &mut Vec<RoleSpec>,
                         stages: &mut Vec<StageSpec>,
                         mcp_bindings: &mut Vec<McpBindingSpec>|
     -> Result<(), DomainPackError> {
        match section {
            TomlSection::Root => Ok(()),
            TomlSection::Artifacts => {
                if let Some(b) = cur_artifact.take() {
                    artifacts.push(b.build()?);
                }
                Ok(())
            }
            TomlSection::Roles => {
                if let Some(b) = cur_role.take() {
                    roles.push(b.build()?);
                }
                Ok(())
            }
            TomlSection::Stages => {
                if let Some(b) = cur_stage.take() {
                    stages.push(b.build()?);
                }
                Ok(())
            }
            TomlSection::McpBindings => {
                if let Some(b) = cur_binding.take() {
                    mcp_bindings.push(b.build()?);
                }
                Ok(())
            }
        }
    };

    while idx < lines.len() {
        let line_no = idx + 1;
        let stripped = strip_toml_comment(lines[idx]);
        let trimmed = stripped.trim();
        idx += 1;

        if trimmed.is_empty() {
            continue;
        }

        if let Some(after_open) = trimmed.strip_prefix("[[") {
            let table_name = after_open
                .strip_suffix("]]")
                .map(str::trim)
                .ok_or_else(|| toml_err(line_no, "malformed array-of-tables header"))?;
            if table_name.is_empty() {
                return Err(toml_err(line_no, "empty table section name"));
            }

            flush_current(
                section,
                &mut cur_artifact,
                &mut cur_role,
                &mut cur_stage,
                &mut cur_binding,
                &mut artifacts,
                &mut roles,
                &mut stages,
                &mut mcp_bindings,
            )?;
            seen_keys.clear();

            match table_name {
                "artifacts" => {
                    section = TomlSection::Artifacts;
                    cur_artifact = Some(ArtifactBuilder {
                        start_line: line_no,
                        ..ArtifactBuilder::default()
                    });
                }
                "roles" => {
                    section = TomlSection::Roles;
                    cur_role = Some(RoleBuilder {
                        start_line: line_no,
                        ..RoleBuilder::default()
                    });
                }
                "stages" => {
                    section = TomlSection::Stages;
                    cur_stage = Some(StageBuilder {
                        start_line: line_no,
                        ..StageBuilder::default()
                    });
                }
                "mcp_bindings" => {
                    section = TomlSection::McpBindings;
                    cur_binding = Some(McpBindingBuilder {
                        start_line: line_no,
                        ..McpBindingBuilder::default()
                    });
                }
                other => {
                    return Err(toml_err(
                        line_no,
                        format!("unknown table section '[[{other}]]'"),
                    ));
                }
            }
            continue;
        }

        if trimmed.starts_with('[') {
            return Err(toml_err(
                line_no,
                format!("unsupported table header '{trimmed}'; expected '[[section]]'"),
            ));
        }

        let (key_raw, val_first_raw) = trimmed
            .split_once('=')
            .ok_or_else(|| toml_err(line_no, "expected 'key = value' pair"))?;
        let key = key_raw.trim();
        if !is_valid_toml_key(key) {
            return Err(toml_err(line_no, format!("invalid key name '{key}'")));
        }
        if !seen_keys.insert(key.to_string()) {
            return Err(toml_err(
                line_no,
                format!("duplicate key '{key}' in section"),
            ));
        }

        let mut value_buf = val_first_raw.trim().to_string();
        if value_buf.starts_with('[') {
            let mut depth = update_bracket_depth(&value_buf, 0, line_no)?;
            while depth > 0 {
                if idx >= lines.len() {
                    return Err(toml_err(line_no, format!("unclosed array for key '{key}'")));
                }
                let cont_line_no = idx + 1;
                let cont = strip_toml_comment(lines[idx]);
                idx += 1;
                value_buf.push('\n');
                value_buf.push_str(cont);
                depth = update_bracket_depth(cont, depth, cont_line_no)?;
            }
        }

        let value = parse_toml_value(&value_buf, line_no)?;

        match section {
            TomlSection::Root => match key {
                "pack_id" => pack_id = Some(value.into_string(key, line_no)?),
                "name" => name = Some(value.into_string(key, line_no)?),
                "domain" => domain = Some(value.into_string(key, line_no)?),
                "version" => version = Some(value.into_string(key, line_no)?),
                "description" => description = Some(value.into_string(key, line_no)?),
                "keywords" => keywords = Some(value.into_str_array(key, line_no)?),
                "synthesized" => synthesized = Some(value.into_bool(key, line_no)?),
                "default_risk_tier" => {
                    let s = value.into_string(key, line_no)?;
                    default_risk_tier = Some(RiskTier::parse(&s).ok_or_else(|| {
                        toml_err(line_no, format!("invalid risk_tier value '{s}'"))
                    })?);
                }
                "verifier_tier" => {
                    let s = value.into_string(key, line_no)?;
                    verifier_tier = Some(VerifierTier::parse(&s).ok_or_else(|| {
                        toml_err(line_no, format!("invalid verifier_tier value '{s}'"))
                    })?);
                }
                "rubric" => rubric = Some(value.into_str_array(key, line_no)?),
                other => {
                    return Err(toml_err(line_no, format!("unknown root key '{other}'")));
                }
            },
            TomlSection::Artifacts => {
                let builder = cur_artifact
                    .as_mut()
                    .ok_or_else(|| toml_err(line_no, "internal parser error: missing artifact"))?;
                match key {
                    "artifact_key" => builder.artifact_key = Some(value.into_string(key, line_no)?),
                    "kind" => builder.kind = Some(value.into_string(key, line_no)?),
                    "description" => builder.description = Some(value.into_string(key, line_no)?),
                    "required" => builder.required = Some(value.into_bool(key, line_no)?),
                    other => {
                        return Err(toml_err(
                            line_no,
                            format!("unknown key '{other}' in [[artifacts]]"),
                        ));
                    }
                }
            }
            TomlSection::Roles => {
                let builder = cur_role
                    .as_mut()
                    .ok_or_else(|| toml_err(line_no, "internal parser error: missing role"))?;
                match key {
                    "role_id" => builder.role_id = Some(value.into_string(key, line_no)?),
                    "profile_id" => builder.profile_id = Some(value.into_string(key, line_no)?),
                    "member_role" => builder.member_role = Some(value.into_string(key, line_no)?),
                    "description" => builder.description = Some(value.into_string(key, line_no)?),
                    "required" => builder.required = Some(value.into_bool(key, line_no)?),
                    other => {
                        return Err(toml_err(
                            line_no,
                            format!("unknown key '{other}' in [[roles]]"),
                        ));
                    }
                }
            }
            TomlSection::Stages => {
                let builder = cur_stage
                    .as_mut()
                    .ok_or_else(|| toml_err(line_no, "internal parser error: missing stage"))?;
                match key {
                    "stage" => builder.stage = Some(value.into_string(key, line_no)?),
                    "name" => builder.name = Some(value.into_string(key, line_no)?),
                    "risk_tier" => {
                        let s = value.into_string(key, line_no)?;
                        builder.risk_tier = Some(RiskTier::parse(&s).ok_or_else(|| {
                            toml_err(line_no, format!("invalid risk_tier value '{s}'"))
                        })?);
                    }
                    "requires_human_approval" => {
                        builder.requires_human_approval = Some(value.into_bool(key, line_no)?);
                    }
                    "requires_sprt" => {
                        builder.requires_sprt = Some(value.into_bool(key, line_no)?);
                    }
                    "requires_conformal" => {
                        builder.requires_conformal = Some(value.into_bool(key, line_no)?);
                    }
                    "verifier_tier" => {
                        let s = value.into_string(key, line_no)?;
                        builder.verifier_tier = Some(VerifierTier::parse(&s).ok_or_else(|| {
                            toml_err(line_no, format!("invalid verifier_tier value '{s}'"))
                        })?);
                    }
                    "required_artifacts" => {
                        builder.required_artifacts = Some(value.into_str_array(key, line_no)?);
                    }
                    "verifier_cmd_template" => {
                        builder.verifier_cmd_template = Some(value.into_string(key, line_no)?);
                    }
                    other => {
                        return Err(toml_err(
                            line_no,
                            format!("unknown key '{other}' in [[stages]]"),
                        ));
                    }
                }
            }
            TomlSection::McpBindings => {
                let builder = cur_binding
                    .as_mut()
                    .ok_or_else(|| toml_err(line_no, "internal parser error: missing binding"))?;
                match key {
                    "binding_id" => builder.binding_id = Some(value.into_string(key, line_no)?),
                    "tool_name" => builder.tool_name = Some(value.into_string(key, line_no)?),
                    "stage" => builder.stage = Some(value.into_string(key, line_no)?),
                    "purpose" => builder.purpose = Some(value.into_string(key, line_no)?),
                    "required" => builder.required = Some(value.into_bool(key, line_no)?),
                    other => {
                        return Err(toml_err(
                            line_no,
                            format!("unknown key '{other}' in [[mcp_bindings]]"),
                        ));
                    }
                }
            }
        }
    }

    flush_current(
        section,
        &mut cur_artifact,
        &mut cur_role,
        &mut cur_stage,
        &mut cur_binding,
        &mut artifacts,
        &mut roles,
        &mut stages,
        &mut mcp_bindings,
    )?;

    Ok(DomainPack {
        pack_id: req_field(pack_id, "pack_id", 1)?,
        name: req_field(name, "name", 1)?,
        domain: req_field(domain, "domain", 1)?,
        version: req_field(version, "version", 1)?,
        description: req_field(description, "description", 1)?,
        keywords: keywords.unwrap_or_default(),
        synthesized: synthesized.unwrap_or(false),
        default_risk_tier: req_field(default_risk_tier, "default_risk_tier", 1)?,
        verifier_tier: req_field(verifier_tier, "verifier_tier", 1)?,
        rubric: req_field(rubric, "rubric", 1)?,
        artifacts,
        roles,
        stages,
        mcp_bindings,
    })
}

fn svec(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn art(key: &str, kind: &str, desc: &str, required: bool) -> ArtifactSpec {
    ArtifactSpec {
        artifact_key: key.to_string(),
        kind: kind.to_string(),
        description: desc.to_string(),
        required,
    }
}

fn role(id: &str, profile: &str, member_role: &str, desc: &str, required: bool) -> RoleSpec {
    RoleSpec {
        role_id: id.to_string(),
        profile_id: profile.to_string(),
        member_role: member_role.to_string(),
        description: desc.to_string(),
        required,
    }
}

#[allow(clippy::too_many_arguments)]
fn stage(
    id: &str,
    name: &str,
    risk_tier: RiskTier,
    requires_human_approval: bool,
    requires_sprt: bool,
    requires_conformal: bool,
    verifier_tier: VerifierTier,
    required_artifacts: &[&str],
    verifier_cmd_template: Option<&str>,
) -> StageSpec {
    StageSpec {
        stage: id.to_string(),
        name: name.to_string(),
        risk_tier,
        requires_human_approval,
        requires_sprt,
        requires_conformal,
        verifier_tier,
        required_artifacts: svec(required_artifacts),
        verifier_cmd_template: verifier_cmd_template.map(ToOwned::to_owned),
    }
}

fn binding(id: &str, tool: &str, stage_id: &str, purpose: &str, required: bool) -> McpBindingSpec {
    McpBindingSpec {
        binding_id: id.to_string(),
        tool_name: tool.to_string(),
        stage: stage_id.to_string(),
        purpose: purpose.to_string(),
        required,
    }
}

pub fn builtin_domain_packs() -> Vec<DomainPack> {
    let mut packs = vec![
        DomainPack {
            pack_id: "software-engineering".to_string(),
            name: "Software Engineering Pack".to_string(),
            domain: "software_engineering".to_string(),
            version: "1.0.0".to_string(),
            description: "End-to-end engineering delivery with architecture specs, formal proof verification, automated CI testing, and gated PR merges.".to_string(),
            keywords: svec(&[
                "software", "engineering", "rust", "typescript", "pr", "pull request",
                "cargo", "build", "compile", "unit test", "integration", "refactor",
                "bugfix", "backend", "frontend", "api", "ci", "merge", "deploy", "codebase", "git",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Specification defines explicit module boundaries, contracts, and failure modes.",
                "Code changes compile cleanly without new warnings and pass unit plus integration tests.",
                "Critical invariants pass formal proof verification with a recorded trust trail.",
                "Adversarial critique findings of severity blocker or major are resolved with evidence.",
                "Production merge or release waits for human approval and non-abstaining conformal check.",
            ]),
            artifacts: vec![
                art("spec_doc", "spec", "Architecture and contract specification", true),
                art("code_diff", "diff", "Scoped source code diff", true),
                art("proof_report", "proof_report", "Formal invariant verification report", false),
                art("test_report", "test_report", "Automated unit, integration, and CI test log", true),
                art("pr_bundle", "pr", "Pull request summary and merge checklist", true),
            ],
            roles: vec![
                role("architect", "profile-architect", "worker", "Designs module boundaries and conflict-free DAG tasks", true),
                role("implementer", "profile-backend-general", "worker", "Implements scoped backend or core changes", true),
                role("prover", "profile-prover", "verifier", "Checks formal invariants and adversarial mutants", false),
                role("qa", "profile-qa-e2e", "verifier", "Runs automated tests and regression checks", true),
                role("critic", "profile-critic", "verifier", "Audits diffs for logic bugs and edge cases", true),
                role("release", "profile-devops-ci", "worker", "Prepares CI verification and release artifacts", false),
            ],
            stages: vec![
                stage("spec_design", "Specification & DAG Design", RiskTier::Tier0, false, false, false, VerifierTier::EmpiricalTool, &["spec_doc"], None),
                stage("implement_code", "Scoped Implementation", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["code_diff"], Some("cargo check --workspace")),
                stage("formal_proof", "Formal Invariant Verification", RiskTier::Tier1, false, true, false, VerifierTier::HardFormal, &["proof_report"], Some("pdd-prove --plan {{plan_path}}")),
                stage("test_and_ci", "Automated Testing & CI", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["test_report"], Some("cargo test --workspace")),
                stage("human_approval_gate", "Merge & Release Approval Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["pr_bundle"], None),
            ],
            mcp_bindings: vec![
                binding("se-git-diff", "git_diff", "implement_code", "Inspect scoped diff before verification", true),
                binding("se-cargo-check", "cargo_check", "test_and_ci", "Run compiler and test diagnostics", true),
                binding("se-gh-pr", "gh_pr_create", "human_approval_gate", "Prepare pull request for gated merge", false),
            ],
        },
        DomainPack {
            pack_id: "quant-finance".to_string(),
            name: "Quantitative Finance Pack".to_string(),
            domain: "quant_finance".to_string(),
            version: "1.0.0".to_string(),
            description: "Systematic research, reproducible backtesting, independent risk veto audits, and human-gated live order execution.".to_string(),
            keywords: svec(&[
                "quant", "finance", "trading", "portfolio", "sharpe", "backtest", "alpha",
                "drawdown", "position sizing", "slippage", "order", "equity", "market",
                "volatility", "earnings", "risk", "hedge", "factor", "sortino", "calmar",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Thesis specifies entry, invalidation stop-loss, horizon, and primary source citations.",
                "Backtest uses out-of-sample splits with explicit fees, slippage, and survivorship controls.",
                "Risk audit quantifies max drawdown, concentration, and tail-loss stress scenarios.",
                "Live capital execution never bypasses human approval or conformal uncertainty checks.",
            ]),
            artifacts: vec![
                art("trade_thesis", "spec", "Falsifiable market thesis with data citations", true),
                art("backtest_report", "benchmark", "Out-of-sample Sharpe, drawdown, and turnover report", true),
                art("risk_audit_log", "log", "Independent risk officer stress-test and veto log", true),
                art("order_ticket", "spec", "Proposed live order ticket awaiting human sign-off", true),
            ],
            roles: vec![
                role("quant_analyst", "profile-quant-analyst", "worker", "Formulates hypotheses and executes backtests", true),
                role("risk_officer", "profile-risk-officer", "verifier", "Exercises veto power on drawdown and tail risk", true),
                role("fact_checker", "profile-fact-checker", "verifier", "Validates filings, prices, and macro citations", true),
                role("judge", "profile-judge", "verifier", "Arbitrates contested thesis versus risk objections", false),
            ],
            stages: vec![
                stage("market_research", "Market & Catalyst Research", RiskTier::Tier0, false, false, false, VerifierTier::ProbabilisticAdversarial, &["trade_thesis"], None),
                stage("backtest_simulation", "Out-of-Sample Backtest", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["backtest_report"], Some("pytest tests/backtest --strategy {{strategy_id}}")),
                stage("risk_audit", "Independent Risk Audit", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["risk_audit_log"], Some("python scripts/risk_check.py --max-dd {{max_drawdown}}")),
                stage("human_approval_gate", "Live Order Approval Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["order_ticket"], None),
            ],
            mcp_bindings: vec![
                binding("qf-market-data", "market_data_fetch", "market_research", "Retrieve OHLCV and fundamental snapshots", true),
                binding("qf-backtest", "backtest_runner", "backtest_simulation", "Run parameterized strategy backtests", true),
                binding("qf-broker", "broker_order_submit", "human_approval_gate", "Stage approved live order execution", false),
            ],
        },
        DomainPack {
            pack_id: "growth-seo-content".to_string(),
            name: "Growth, SEO & Content Pack".to_string(),
            domain: "growth_seo_content".to_string(),
            version: "1.0.0".to_string(),
            description: "Audience research, SEO funnel copywriting, citation fact-checking, and human-approved campaign publishing.".to_string(),
            keywords: svec(&[
                "growth", "seo", "content", "funnel", "copywriting", "blog", "social",
                "newsletter", "conversion", "keyword", "serp", "backlink", "campaign",
                "landing page", "audience", "distribution", "ctr", "analytics", "publish", "editorial",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::ProbabilisticAdversarial,
            rubric: svec(&[
                "Keyword and audience brief maps search intent to funnel conversion stage.",
                "Every statistic, quote, and product claim is verified against primary sources.",
                "Metadata, readability, headings, and internal links pass automated SEO checks.",
                "External publishing pauses for human approval after conformal confidence checks.",
            ]),
            artifacts: vec![
                art("keyword_brief", "spec", "Search intent, SERP gap, and funnel brief", true),
                art("content_draft", "spec", "Draft copy with hooks, CTAs, and structure", true),
                art("fact_check_report", "test_report", "Source verification and SEO lint findings", true),
                art("publish_package", "other", "Final channel-formatted publishing bundle", true),
            ],
            roles: vec![
                role("strategist", "profile-content-strategist", "worker", "Researches intent and drafts funnel content", true),
                role("fact_checker", "profile-fact-checker", "verifier", "Verifies statistics, URLs, and brand claims", true),
                role("critic", "profile-critic", "verifier", "Stress-tests positioning, clarity, and conversion friction", true),
                role("judge", "profile-judge", "verifier", "Resolves editorial disagreements before sign-off", false),
            ],
            stages: vec![
                stage("audience_research", "Audience & Keyword Research", RiskTier::Tier0, false, false, false, VerifierTier::ProbabilisticAdversarial, &["keyword_brief"], None),
                stage("draft_and_optimize", "Editorial Drafting", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["content_draft"], None),
                stage("fact_and_seo_review", "Fact Check & SEO Audit", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["fact_check_report"], Some("node scripts/seo_lint.mjs --draft {{draft_path}}")),
                stage("human_approval_gate", "Public Publishing Gate", RiskTier::Tier2, true, true, true, VerifierTier::ProbabilisticAdversarial, &["publish_package"], None),
            ],
            mcp_bindings: vec![
                binding("gsc-analytics", "gsc_search_analytics", "audience_research", "Query impressions, clicks, and CTR opportunities", true),
                binding("ph-exec", "posthog_exec", "fact_and_seo_review", "Inspect funnel conversion cohorts", false),
                binding("cms-publish", "cms_publish_draft", "human_approval_gate", "Publish approved content bundle to CMS", false),
            ],
        },
        DomainPack {
            pack_id: "math-science".to_string(),
            name: "Mathematics & Formal Science Pack".to_string(),
            domain: "math_science".to_string(),
            version: "1.0.0".to_string(),
            description: "Theorem formalization, symbolic counterexample hunting, machine-checked Lean or Verus proofs, and trust-trail review.".to_string(),
            keywords: svec(&[
                "math", "mathematics", "theorem", "lemma", "proof", "lean", "lean4",
                "verus", "sympy", "formal", "axiom", "counterexample", "conjecture",
                "algebra", "topology", "analysis", "simulation", "equation", "derivation",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier1,
            verifier_tier: VerifierTier::HardFormal,
            rubric: svec(&[
                "Problem statement formalizes hypotheses, domains, and boundary conditions unambiguously.",
                "Symbolic and numeric probes fail to produce a counterexample on edge cases.",
                "Kernel checker compiles every lemma with zero sorry placeholders or unproven axioms.",
                "Trust trail clearly separates proven statements, tested claims, and assumptions.",
            ]),
            artifacts: vec![
                art("problem_spec", "spec", "Formal theorem statement and domain constraints", true),
                art("counterexample_log", "log", "SymPy and numeric counterexample search log", true),
                art("proof_report", "proof_report", "Kernel-checked proof output and axiom listing", true),
                art("trust_trail", "spec", "Consolidated summary of proven facts and assumptions", true),
            ],
            roles: vec![
                role("researcher", "profile-math-researcher", "worker", "Explores proof strategies and counterexamples", true),
                role("prover", "profile-prover", "verifier", "Formalizes and checks lemmas in proof assistant", true),
                role("critic", "profile-critic", "verifier", "Audits hidden assumptions and quantifier scope", true),
                role("judge", "profile-judge", "verifier", "Certifies completeness of proof obligations", false),
            ],
            stages: vec![
                stage("formalize_statement", "Statement Formalization", RiskTier::Tier0, false, false, false, VerifierTier::HardFormal, &["problem_spec"], None),
                stage("counterexample_search", "Counterexample Search", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["counterexample_log"], Some("python scripts/check_sympy.py --problem {{problem_id}}")),
                stage("formal_verification", "Kernel Proof Verification", RiskTier::Tier1, false, true, false, VerifierTier::HardFormal, &["proof_report"], Some("lake build {{theorem_module}}")),
                stage("trust_trail_signoff", "Trust Trail Publication Gate", RiskTier::Tier2, true, true, true, VerifierTier::HardFormal, &["trust_trail"], None),
            ],
            mcp_bindings: vec![
                binding("ms-lean", "lean_check", "formal_verification", "Typecheck Lean 4 modules and lemmas", true),
                binding("ms-sympy", "sympy_eval", "counterexample_search", "Run symbolic checks and edge-case probes", false),
                binding("ms-verus", "verus_verify", "formal_verification", "Verify Rust-embedded formal specifications", false),
            ],
        },
        DomainPack {
            pack_id: "data-ml".to_string(),
            name: "Data & Machine Learning Pack".to_string(),
            domain: "data_ml".to_string(),
            version: "1.0.0".to_string(),
            description: "Dataset profiling, reproducible feature engineering and training, drift evaluation, and gated production model promotion.".to_string(),
            keywords: svec(&[
                "data", "ml", "machine learning", "feature", "drift", "training", "dataset",
                "pipeline", "model", "evaluation", "sql", "notebook", "embedding",
                "hyperparameter", "ablation", "auc", "f1", "inference", "registry", "etl",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Data profile documents schema, missingness, leakage guards, and split integrity.",
                "Training run is deterministic and logs metrics against a simple baseline.",
                "Feature drift, calibration, and slice fairness checks pass predefined thresholds.",
                "Production model promotion requires human approval and conformal abstention checks.",
            ]),
            artifacts: vec![
                art("data_profile_report", "test_report", "Schema, null-rate, and leakage audit", true),
                art("training_metrics", "benchmark", "Cross-validation and ablation metrics", true),
                art("drift_report", "test_report", "Feature drift and slice evaluation report", true),
                art("model_card", "spec", "Model card documenting intended use and limits", true),
            ],
            roles: vec![
                role("data_eng", "profile-db-perf", "worker", "Optimizes SQL pipelines and feature freshness", true),
                role("ml_architect", "profile-architect", "worker", "Designs modeling contracts and evaluation splits", true),
                role("evaluator", "profile-qa-e2e", "verifier", "Validates inference contracts and drift tests", true),
                role("critic", "profile-critic", "verifier", "Hunts for target leakage and spurious correlations", true),
            ],
            stages: vec![
                stage("data_profile", "Dataset & Schema Profiling", RiskTier::Tier0, false, false, false, VerifierTier::EmpiricalTool, &["data_profile_report"], Some("python scripts/profile_data.py --table {{dataset}}")),
                stage("feature_and_train", "Feature Engineering & Training", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["training_metrics"], Some("python scripts/train.py --config {{config_path}}")),
                stage("eval_and_drift_gate", "Evaluation & Drift Audit", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["drift_report"], Some("python scripts/eval_drift.py --run {{run_id}}")),
                stage("human_approval_gate", "Production Model Promotion Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["model_card"], None),
            ],
            mcp_bindings: vec![
                binding("ml-sql", "sql_query", "data_profile", "Profile source tables and feature distributions", true),
                binding("ml-drift", "drift_monitor", "eval_and_drift_gate", "Measure PSI, KS, and cohort drift metrics", true),
                binding("ml-registry", "mlflow_registry", "human_approval_gate", "Promote approved model artifact to registry", false),
            ],
        },
        DomainPack {
            pack_id: "legal-compliance".to_string(),
            name: "Legal & Compliance Pack".to_string(),
            domain: "legal_compliance".to_string(),
            version: "1.0.0".to_string(),
            description: "Contract intake, clause redlining, GDPR/SOC2 regulatory cross-checking, and human-counsel approval for external filings.".to_string(),
            keywords: svec(&[
                "legal", "compliance", "gdpr", "contract", "privacy", "hipaa", "soc2",
                "clause", "dpa", "liability", "indemnity", "regulation", "audit", "counsel",
                "filing", "policy", "consent", "terms", "jurisdiction", "statutory",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::ProbabilisticAdversarial,
            rubric: svec(&[
                "Every clause risk maps explicitly to jurisdiction, obligation, and regulatory citation.",
                "Redlines preserve commercial intent while capping indemnity and privacy exposure.",
                "Adversarial review tests ambiguous definitions, notice windows, and termination triggers.",
                "External filing, signature, or regulatory submission strictly requires human counsel sign-off.",
            ]),
            artifacts: vec![
                art("contract_intake", "spec", "Document inventory, parties, and jurisdiction scope", true),
                art("redline_diff", "diff", "Clause-by-clause tracked redline revisions", true),
                art("compliance_matrix", "test_report", "Regulatory control mapping and open gaps", true),
                art("signoff_memo", "spec", "Executive legal summary for counsel approval", true),
            ],
            roles: vec![
                role("reviewer", "profile-compliance-auditor", "verifier", "Cross-checks statutory clauses and citations", true),
                role("privacy_auditor", "profile-sec-auditor", "verifier", "Audits data handling, DPA, and security schedules", true),
                role("critic", "profile-critic", "verifier", "Challenges loopholes and liability edge cases", true),
                role("judge", "profile-judge", "verifier", "Synthesizes fallback positions for sign-off", true),
            ],
            stages: vec![
                stage("clause_intake", "Contract & Scope Intake", RiskTier::Tier0, false, false, false, VerifierTier::ProbabilisticAdversarial, &["contract_intake"], None),
                stage("redline_drafting", "Clause Redlining", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["redline_diff"], None),
                stage("regulatory_cross_check", "Regulatory Cross-Check", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["compliance_matrix"], None),
                stage("human_approval_gate", "External Filing & Sign-Off Gate", RiskTier::Tier2, true, true, true, VerifierTier::ProbabilisticAdversarial, &["signoff_memo"], None),
            ],
            mcp_bindings: vec![
                binding("lc-doc-compare", "doc_compare", "redline_drafting", "Generate clause diffs across document versions", true),
                binding("lc-citations", "citation_lookup", "regulatory_cross_check", "Verify statutory references and amendments", true),
                binding("lc-esign", "esign_prepare", "human_approval_gate", "Stage approved agreement for signature", false),
            ],
        },
        DomainPack {
            pack_id: "security-red-team".to_string(),
            name: "Security & Red Team Pack".to_string(),
            domain: "security_red_team".to_string(),
            version: "1.0.0".to_string(),
            description: "Threat modeling, sandboxed OWASP exploit reproduction, remediation verification, and gated disclosure or live testing.".to_string(),
            keywords: svec(&[
                "security", "red team", "owasp", "pentest", "penetration", "vulnerability",
                "exploit", "cve", "csrf", "xss", "sqli", "ssrf", "injection", "auth",
                "threat model", "hardening", "disclosure", "fuzz", "sast", "dast",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Threat model enumerates trust boundaries, assets, and attacker capabilities.",
                "Every finding includes a reproducible sandbox proof-of-concept and severity rationale.",
                "Fixes pass regression exploit tests and automated static security scans.",
                "Active target testing or external vulnerability disclosure requires human approval.",
            ]),
            artifacts: vec![
                art("threat_model", "spec", "Trust boundary and attack surface inventory", true),
                art("poc_repro", "log", "Sandboxed proof-of-concept reproduction output", true),
                art("audit_findings", "test_report", "Scanner results and remediation verification", true),
                art("disclosure_brief", "spec", "Coordinated disclosure or live-test authorization brief", true),
            ],
            roles: vec![
                role("sec_auditor", "profile-sec-auditor", "verifier", "Leads threat modeling and static/dynamic audits", true),
                role("red_teamer", "profile-critic", "verifier", "Develops sandboxed adversarial exploit probes", true),
                role("verifier", "profile-qa-e2e", "verifier", "Replays patches to confirm exploit closure", true),
                role("judge", "profile-judge", "verifier", "Scores severity and adjudicates risk acceptance", false),
            ],
            stages: vec![
                stage("threat_modeling", "Threat Modeling & Scoping", RiskTier::Tier0, false, false, false, VerifierTier::ProbabilisticAdversarial, &["threat_model"], None),
                stage("sandbox_exploit_repro", "Sandboxed PoC Reproduction", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["poc_repro"], Some("python scripts/repro_poc.py --target sandbox://{{target}}")),
                stage("remediation_verify", "Remediation & Scan Verification", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["audit_findings"], Some("cargo audit")),
                stage("human_approval_gate", "Live Test & Disclosure Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["disclosure_brief"], None),
            ],
            mcp_bindings: vec![
                binding("sec-sast", "sast_scanner", "remediation_verify", "Run static vulnerability rule scans", true),
                binding("sec-sandbox", "sandbox_runner", "sandbox_exploit_repro", "Execute isolated PoC tests without production impact", true),
                binding("sec-advisory", "advisory_draft", "human_approval_gate", "Prepare coordinated disclosure draft", false),
            ],
        },
        DomainPack {
            pack_id: "product-design".to_string(),
            name: "Product & UX Design Pack".to_string(),
            domain: "product_design".to_string(),
            version: "1.0.0".to_string(),
            description: "PRD discovery, Figma or Paper prototyping, accessibility checks, adversarial UX critique, and gated launch sign-off.".to_string(),
            keywords: svec(&[
                "product", "design", "figma", "onboarding", "ux", "ui", "wireframe",
                "prototype", "accessibility", "a11y", "flow", "journey", "persona",
                "prd", "usability", "typography", "token", "layout", "spec", "launch",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::ProbabilisticAdversarial,
            rubric: svec(&[
                "PRD defines user problem, success metrics, empty states, and error recovery paths.",
                "Prototypes maintain contrast, keyboard navigation, ARIA labels, and responsive spacing.",
                "Critique verifies flow coherence across first-time and returning user journeys.",
                "Public launch or irreversible spec lock requires human approval after conformal review.",
            ]),
            artifacts: vec![
                art("prd_spec", "spec", "Product requirements and user journey map", true),
                art("ui_screenshot", "screenshot", "Rendered screens across key states and viewports", true),
                art("a11y_report", "test_report", "Accessibility contrast and keyboard audit", true),
                art("launch_checklist", "spec", "Final launch readiness and rollout sign-off", true),
            ],
            roles: vec![
                role("designer", "profile-frontend-ui", "worker", "Builds UI prototypes, tokens, and responsive layouts", true),
                role("architect", "profile-architect", "worker", "Aligns UX flows with technical and data contracts", true),
                role("critic", "profile-critic", "verifier", "Red-teams onboarding friction and edge states", true),
                role("qa", "profile-qa-e2e", "verifier", "Checks accessibility and visual regressions", false),
            ],
            stages: vec![
                stage("discovery_and_prd", "Discovery & PRD Framing", RiskTier::Tier0, false, false, false, VerifierTier::ProbabilisticAdversarial, &["prd_spec"], None),
                stage("prototype_and_tokens", "Prototype & A11y Checks", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["ui_screenshot", "a11y_report"], Some("npm run test:a11y -- {{flow_id}}")),
                stage("ux_critique", "Adversarial UX Critique", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["ui_screenshot"], None),
                stage("human_approval_gate", "Launch & Spec Lock Gate", RiskTier::Tier2, true, true, true, VerifierTier::ProbabilisticAdversarial, &["launch_checklist"], None),
            ],
            mcp_bindings: vec![
                binding("pd-screenshot", "paper_get_screenshot", "prototype_and_tokens", "Capture artboard renders for visual QA", false),
                binding("pd-jsx", "paper_write_jsx", "prototype_and_tokens", "Update interactive design frames", false),
                binding("pd-tokens", "design_token_sync", "human_approval_gate", "Export finalized design tokens on approval", false),
            ],
        },
        DomainPack {
            pack_id: "operations-business".to_string(),
            name: "Operations & Business Pack".to_string(),
            domain: "operations_business".to_string(),
            version: "1.0.0".to_string(),
            description: "Operational intake, vendor SLA and unit-cost modeling, stakeholder challenge, and gated budget or vendor commitments.".to_string(),
            keywords: svec(&[
                "operations", "business", "vendor", "sla", "procurement", "budget",
                "invoice", "forecast", "runway", "sop", "capacity", "logistics",
                "supply chain", "kpi", "okr", "escalation", "pricing", "cost", "renewal", "finance ops",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Operational brief states baselines, owners, escalation paths, and SLA targets.",
                "Cost and variance models reconcile line items against current run-rate assumptions.",
                "Counter-analysis flags single-vendor lock-in, renewal traps, and capacity bottlenecks.",
                "External purchase orders or binding SLA commitments strictly require human approval.",
            ]),
            artifacts: vec![
                art("ops_brief", "spec", "Process baseline, stakeholders, and target SLAs", true),
                art("sla_model", "benchmark", "Vendor SLA penalty, uptime, and capacity model", true),
                art("budget_variance", "test_report", "Cost forecast and sensitivity table", true),
                art("vendor_commitment", "spec", "Final commitment memo awaiting executive sign-off", true),
            ],
            roles: vec![
                role("optimizer", "profile-optimizer", "monitor", "Models cost efficiency, throughput, and waste", true),
                role("fact_checker", "profile-fact-checker", "verifier", "Audits invoices, quotes, and SLA figures", true),
                role("critic", "profile-critic", "verifier", "Challenges hidden renewal fees and operational risks", true),
                role("judge", "profile-judge", "verifier", "Recommends final vendor selection on evidence", false),
            ],
            stages: vec![
                stage("ops_intake", "Operational Intake & Baselines", RiskTier::Tier0, false, false, false, VerifierTier::EmpiricalTool, &["ops_brief"], None),
                stage("cost_and_sla_modeling", "SLA & Cost Modeling", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["sla_model", "budget_variance"], Some("python scripts/model_sla.py --vendor {{vendor_id}}")),
                stage("stakeholder_critique", "Risk & Vendor Critique", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["budget_variance"], None),
                stage("human_approval_gate", "Vendor & Budget Commitment Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["vendor_commitment"], None),
            ],
            mcp_bindings: vec![
                binding("ob-erp", "erp_read_vendor", "ops_intake", "Fetch historical spend and SLA records", true),
                binding("ob-sheet", "spreadsheet_check", "cost_and_sla_modeling", "Validate financial workbook formulas", false),
                binding("ob-po", "po_draft_submit", "human_approval_gate", "Stage approved purchase order draft", false),
            ],
        },
        DomainPack {
            pack_id: "academic-research".to_string(),
            name: "Academic Research Pack".to_string(),
            domain: "academic_research".to_string(),
            version: "1.0.0".to_string(),
            description: "Systematic literature survey, statistical meta-analysis, adversarial peer review, and gated manuscript submission.".to_string(),
            keywords: svec(&[
                "academic", "research", "literature", "meta-analysis", "systematic review",
                "citation", "arxiv", "paper", "manuscript", "peer review", "methodology",
                "hypothesis", "p-value", "effect size", "prisma", "bibtex", "journal",
                "preprint", "replication", "experiment",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::ProbabilisticAdversarial,
            rubric: svec(&[
                "Search protocol records databases, inclusion criteria, and screening counts.",
                "Pooled statistics report effect sizes, confidence intervals, and heterogeneity metrics.",
                "Every bibliography entry resolves to an authentic primary source with accurate claims.",
                "Manuscript submission or preprint publication requires human approval sign-off.",
            ]),
            artifacts: vec![
                art("corpus_index", "spec", "PRISMA search log and included study corpus", true),
                art("analysis_report", "benchmark", "Effect sizes, heterogeneity, and sensitivity checks", true),
                art("citation_audit", "test_report", "Verified bibliography and claim-alignment report", true),
                art("manuscript_draft", "spec", "Submission-ready manuscript and cover letter", true),
            ],
            roles: vec![
                role("fact_checker", "profile-fact-checker", "verifier", "Verifies primary citations and extracted findings", true),
                role("analyst", "profile-math-researcher", "worker", "Runs meta-analysis statistics and bias checks", true),
                role("critic", "profile-critic", "verifier", "Acts as adversarial peer reviewer on methods", true),
                role("judge", "profile-judge", "verifier", "Determines readiness against journal rubric", false),
            ],
            stages: vec![
                stage("literature_survey", "Systematic Literature Survey", RiskTier::Tier0, false, false, false, VerifierTier::ProbabilisticAdversarial, &["corpus_index"], None),
                stage("synthesis_and_stats", "Statistical Meta-Analysis", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["analysis_report"], Some("python scripts/meta_analysis.py --data {{corpus_csv}}")),
                stage("peer_review_critique", "Adversarial Peer Review", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["citation_audit"], None),
                stage("human_approval_gate", "Submission & Publication Gate", RiskTier::Tier2, true, true, true, VerifierTier::ProbabilisticAdversarial, &["manuscript_draft"], None),
            ],
            mcp_bindings: vec![
                binding("ar-arxiv", "arxiv_search", "literature_survey", "Search preprints and extract abstracts", true),
                binding("ar-cite", "citation_verifier", "peer_review_critique", "Validate DOIs, titles, and author metadata", true),
                binding("ar-latex", "latex_compile", "human_approval_gate", "Compile camera-ready PDF manuscript", false),
            ],
        },
    ];
    packs.extend(science_domain_packs());
    packs.extend(extended_specialist_domain_packs());
    packs
}

fn extended_specialist_domain_packs() -> Vec<DomainPack> {
    vec![
        DomainPack {
            pack_id: "cloud-platform-iac".to_string(),
            name: "Cloud, Terraform IaC & Kubernetes Platform Pack".to_string(),
            domain: "cloud_platform_iac".to_string(),
            version: "1.0.0".to_string(),
            description: "Multi-cloud architecture (AWS, Azure, GCP, Cloudflare), Terraform/OpenTofu IaC, Kubernetes/Helm platform delivery, Grafana/Prometheus observability, and IAM security gates.".to_string(),
            keywords: svec(&[
                "aws", "amazon web services", "azure", "gcp", "google cloud", "cloudflare",
                "terraform", "opentofu", "bicep",
                "pulumi", "iac", "kubernetes", "k8s", "eks", "aks", "gke", "helm",
                "gitops", "grafana", "prometheus", "opentelemetry", "loki", "promql",
                "observability", "vpc", "iam", "finops", "cdn", "waf",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Architecture enforces least-privilege IAM, short-lived OIDC/workload identity, encryption, and audit logging.",
                "Terraform/Bicep/Helm plans pass validation and static policy scans with zero unintended destroys.",
                "Observability covers RED/USE signals, bounded label cardinality, and SLO burn-rate alerts.",
                "Live cloud applies, DNS/WAF edits, or cluster syncs require explicit human approval.",
            ]),
            artifacts: vec![
                art("infra_spec", "spec", "Cloud topology, IAM boundaries, and cost/RPO estimates", true),
                art("iac_plan", "diff", "Validated Terraform/Bicep/Helm plan diff and policy scan", true),
                art("observability_pack", "test_report", "Grafana dashboard JSON, PromQL rules, and alert test log", true),
                art("change_ticket", "spec", "Production rollout and rollback checklist for approval", true),
            ],
            roles: vec![
                role("cloud_arch", "profile-architect", "worker", "Designs cloud topology, networking, and resilience", true),
                role("iac_eng", "profile-iac-terraform", "worker", "Authors composable IaC modules and verifies plans", true),
                role("k8s_eng", "profile-k8s-platform", "worker", "Hardens containers, Helm charts, and cluster policies", false),
                role("obs_eng", "profile-observability-grafana", "worker", "Builds Grafana dashboards, OTel traces, and SLO alerts", false),
                role("cloud_sec", "profile-cloud-sec-iam", "verifier", "Audits IAM policies, zero-trust boundaries, and SBOMs", true),
            ],
            stages: vec![
                stage("topology_spec", "Cloud & Observability Architecture", RiskTier::Tier0, false, false, false, VerifierTier::EmpiricalTool, &["infra_spec"], None),
                stage("iac_and_manifests", "IaC, Helm & Policy Scan", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["iac_plan"], Some("terraform validate")),
                stage("observability_verify", "Telemetry & Alert Verification", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["observability_pack"], None),
                stage("human_approval_gate", "Live Cloud Apply & Rollout Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["change_ticket"], None),
            ],
            mcp_bindings: vec![],
        },
        DomainPack {
            pack_id: "technical-seo-web-perf".to_string(),
            name: "Technical SEO & Core Web Vitals Pack".to_string(),
            domain: "technical_seo_perf".to_string(),
            version: "1.0.0".to_string(),
            description: "Crawlability, indexing diagnostics, JSON-LD structured data, canonical/hreflang hygiene, Core Web Vitals tuning, and load/performance regression gates.".to_string(),
            keywords: svec(&[
                "technical seo", "core web vitals", "cwv", "lcp", "inp", "cls",
                "json-ld", "structured data", "schema markup", "canonical", "hreflang",
                "sitemap", "robots.txt", "crawl budget", "indexing", "lighthouse", "redirect",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Crawl, status-code, canonical, hreflang, and sitemap findings cite primary rendered HTML or GSC data.",
                "Structured data matches visible page facts and passes schema validation cleanly.",
                "Core Web Vitals and load checks compare reproducible before/after baselines.",
                "Bulk redirects, robots.txt blocks, or noindex rollouts require human approval.",
            ]),
            artifacts: vec![
                art("crawl_audit", "spec", "Indexability, canonical, hreflang, and bot-log findings", true),
                art("markup_diff", "diff", "Scoped HTML, header, sitemap, or JSON-LD changes", true),
                art("perf_report", "benchmark", "Lighthouse/CWV and load-test comparison report", true),
                art("rollout_plan", "spec", "Redirect/indexing rollout and rollback checklist", true),
            ],
            roles: vec![
                role("tech_seo", "profile-technical-seo", "worker", "Audits crawlability, indexing, and structured data", true),
                role("perf_eng", "profile-perf-load-engineer", "verifier", "Runs CWV and reproducible latency/load baselines", true),
                role("frontend", "profile-frontend-ui", "worker", "Implements rendering, asset, and layout-stability fixes", false),
                role("critic", "profile-critic", "verifier", "Challenges accidental de-indexing or redirect loops", true),
            ],
            stages: vec![
                stage("crawl_and_gsc_audit", "Crawl & Indexability Audit", RiskTier::Tier0, false, false, false, VerifierTier::EmpiricalTool, &["crawl_audit"], None),
                stage("markup_and_perf_fix", "Markup, Headers & Speed Fixes", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["markup_diff"], None),
                stage("cwv_verification", "CWV & Load Verification", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["perf_report"], None),
                stage("human_approval_gate", "Indexing & Redirect Release Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["rollout_plan"], None),
            ],
            mcp_bindings: vec![
                binding("tseo-gsc", "gsc_search_analytics", "crawl_and_gsc_audit", "Inspect indexed queries, impressions, and CTR trends", true),
                binding("tseo-inspect", "gsc_batch_url_inspect", "crawl_and_gsc_audit", "Verify canonical selection and indexing status per URL", true),
            ],
        },
        DomainPack {
            pack_id: "ai-llm-engineering".to_string(),
            name: "LLM, RAG & Agent Systems Pack".to_string(),
            domain: "ai_llm_engineering".to_string(),
            version: "1.0.0".to_string(),
            description: "RAG retrieval pipelines, vector embeddings, tool-calling agents, prompt-injection guardrails, and reproducible offline eval gates.".to_string(),
            keywords: svec(&[
                "llm", "rag", "vector", "embedding", "embeddings", "prompt",
                "guardrails", "hallucination", "eval", "evals", "agentic",
                "retrieval", "reranker", "tool-calling", "context window",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Prompt, chunking, retrieval, and tool contracts define latency, token, and cost budgets.",
                "Held-out evaluation suites measure accuracy, groundedness, and regression deltas against a baseline.",
                "Adversarial security checks cover prompt injection, secret/PII leakage, and tool-scope escapes.",
                "Production rollout of autonomous external actions requires human approval.",
            ]),
            artifacts: vec![
                art("ai_design", "spec", "RAG/agent architecture, budgets, and threat model", true),
                art("pipeline_diff", "diff", "Prompt, retrieval, guardrail, or orchestration changes", true),
                art("eval_report", "benchmark", "Held-out eval scores, cost, latency, and injection tests", true),
                art("launch_brief", "spec", "Safety posture and rollout checklist for sign-off", true),
            ],
            roles: vec![
                role("ai_eng", "profile-llm-ai-engineer", "worker", "Designs RAG, embeddings, prompts, and eval harnesses", true),
                role("sec_auditor", "profile-sec-auditor", "verifier", "Audits prompt injection, data egress, and tool permissions", true),
                role("qa", "profile-qa-e2e", "verifier", "Re-runs held-out eval fixtures and failure fallbacks", true),
                role("critic", "profile-critic", "verifier", "Tests hallucination and adversarial edge cases", true),
            ],
            stages: vec![
                stage("eval_and_design", "Architecture & Eval Rubric", RiskTier::Tier0, false, false, false, VerifierTier::EmpiricalTool, &["ai_design"], None),
                stage("pipeline_impl", "RAG, Prompts & Guardrails", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["pipeline_diff"], None),
                stage("eval_and_safety", "Eval & Security Verification", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["eval_report"], None),
                stage("human_approval_gate", "Production AI Rollout Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["launch_brief"], None),
            ],
            mcp_bindings: vec![],
        },
        DomainPack {
            pack_id: "commerce-enterprise-ops".to_string(),
            name: "Payments, ERP/CRM & Corporate Finance Pack".to_string(),
            domain: "commerce_enterprise_ops".to_string(),
            version: "1.0.0".to_string(),
            description: "Payment webhooks, double-entry ledgers, PCI-safe checkout, ERP/CRM integrations (SAP/Odoo/Salesforce), and accounting/tax reconciliation.".to_string(),
            keywords: svec(&[
                "stripe", "payment", "payments", "billing", "webhook", "webhooks",
                "double-entry", "ledger", "pci", "ecommerce", "checkout",
                "erp", "crm", "sap", "odoo", "salesforce", "accounting",
                "ifrs", "gaap", "vas", "tax", "reconciliation", "journal entry",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::EmpiricalTool,
            rubric: svec(&[
                "Money arithmetic uses integer minor units with balanced double-entry ledger invariants.",
                "Webhooks and ERP/CRM sync jobs are idempotent, signature-verified, and dead-letter recoverable.",
                "Accounting/tax reconciliations cite the reporting framework, period, currency, and primary sources.",
                "Live charges, payouts, ERP migrations, or tax filings strictly require human approval.",
            ]),
            artifacts: vec![
                art("domain_contract", "spec", "Ledger invariants, ERP mapping, and tax/framework scope", true),
                art("integration_diff", "diff", "Sandbox payment/ERP code or reconciliation scripts", true),
                art("recon_report", "test_report", "Webhook replay, balance-sheet, and rounding test logs", true),
                art("approval_memo", "spec", "Live cutover or filing package awaiting human sign-off", true),
            ],
            roles: vec![
                role("payments_eng", "profile-payments-commerce", "worker", "Implements idempotent billing, checkout, and ledger logic", true),
                role("erp_arch", "profile-erp-crm-architect", "worker", "Maps canonical ERP/CRM data flows and migrations", false),
                role("accounting", "profile-accounting-tax", "worker", "Reconciles IFRS/GAAP/VAS entries and tax schedules", false),
                role("sec_auditor", "profile-sec-auditor", "verifier", "Checks PCI boundaries, webhook signatures, and secrets", true),
            ],
            stages: vec![
                stage("contract_and_mapping", "Financial & Integration Spec", RiskTier::Tier0, false, false, false, VerifierTier::EmpiricalTool, &["domain_contract"], None),
                stage("sandbox_build", "Sandbox Build & Reconciliation", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["integration_diff"], None),
                stage("audit_and_replay", "Idempotency & Security Check", RiskTier::Tier1, false, true, false, VerifierTier::EmpiricalTool, &["recon_report"], None),
                stage("human_approval_gate", "Live Payment, Cutover & Filing Gate", RiskTier::Tier2, true, true, true, VerifierTier::EmpiricalTool, &["approval_memo"], None),
            ],
            mcp_bindings: vec![],
        },
        DomainPack {
            pack_id: "healthcare-industrial-regulated".to_string(),
            name: "Healthcare, Civil/BIM & Regulated Professions Pack".to_string(),
            domain: "healthcare_industrial".to_string(),
            version: "1.0.0".to_string(),
            description: "Healthcare informatics (HL7/FHIR/HIPAA), clinical evidence synthesis, civil/mechanical/electrical/BIM/GIS engineering drafts, and regulatory compliance gates.".to_string(),
            keywords: svec(&[
                "healthcare", "hl7", "fhir", "hipaa", "clinical", "medical",
                "phi", "icd", "snomed", "loinc", "bim", "gis", "cad",
                "civil", "structural", "mechanical", "electrical", "revit",
            ]),
            synthesized: false,
            default_risk_tier: RiskTier::Tier2,
            verifier_tier: VerifierTier::ProbabilisticAdversarial,
            rubric: svec(&[
                "Data schemas, codes, units, tolerances, and applicable standards are cited explicitly.",
                "PHI/sensitive records enforce de-identification, minimum-necessary access, and encryption.",
                "Every clinical or engineering claim maps to verifiable primary standards or peer-reviewed evidence.",
                "No diagnosis, prescription, or stamped engineering approval occurs without licensed human sign-off.",
            ]),
            artifacts: vec![
                art("regulated_scope", "spec", "Applicable standards, jurisdiction, units, and safety scope", true),
                art("technical_draft", "spec", "Interoperability mapping, clinical synthesis, or engineering draft", true),
                art("compliance_audit", "test_report", "Citation, unit, privacy, and regulatory gap report", true),
                art("human_signoff_pack", "spec", "Summary of limitations for licensed professional approval", true),
            ],
            roles: vec![
                role("health_analyst", "profile-healthcare-clinical", "worker", "Analyzes HL7/FHIR, privacy, and clinical evidence", true),
                role("industrial_eng", "profile-industrial-cad-bim", "worker", "Drafts civil/MEP/BIM/GIS specs with unit checks", false),
                role("compliance", "profile-compliance-auditor", "verifier", "Checks regulatory controls and evidence gaps", true),
                role("fact_checker", "profile-fact-checker", "verifier", "Independently verifies standards and citations", true),
            ],
            stages: vec![
                stage("standards_scoping", "Standards & Jurisdiction Scoping", RiskTier::Tier0, false, false, false, VerifierTier::ProbabilisticAdversarial, &["regulated_scope"], None),
                stage("draft_and_validate", "Technical Draft & Checks", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["technical_draft"], None),
                stage("compliance_verify", "Independent Compliance & Fact Check", RiskTier::Tier1, false, true, false, VerifierTier::ProbabilisticAdversarial, &["compliance_audit"], None),
                stage("human_approval_gate", "Licensed Professional Sign-Off Gate", RiskTier::Tier2, true, true, true, VerifierTier::ProbabilisticAdversarial, &["human_signoff_pack"], None),
            ],
            mcp_bindings: vec![],
        },
    ]
}

/// Research packs that share one stage shape: scope, analyse, verify, human release gate.
fn science_domain_packs() -> Vec<DomainPack> {
    use RiskTier::{Tier1, Tier2};
    use VerifierTier::{EmpiricalTool, ProbabilisticAdversarial};

    [
        (
            "economics",
            "Economics",
            "profile-economist",
            Tier1,
            EmpiricalTool,
            "Economic modeling, causal identification, and policy analysis with replicable estimates.",
            &["economics", "economic", "econometrics", "regression", "elasticity", "inflation", "gdp", "monetary", "fiscal", "macroeconomics", "microeconomics", "labor", "tariff", "causal identification"][..],
            &[
                "Identification strategy and its assumptions are stated and stress-tested.",
                "Estimates report data vintage, standard errors, and robustness specifications.",
                "Code and data reproduce every table; policy claims do not exceed the evidence.",
            ][..],
        ),
        (
            "physics",
            "Physics",
            "profile-physicist",
            Tier1,
            EmpiricalTool,
            "Physical modeling, numerical simulation, and experiment analysis with uncertainty budgets.",
            &["physics", "quantum", "particle", "collision", "relativity", "thermodynamics", "mechanics", "electromagnetism", "optics", "astrophysics", "cosmology", "plasma", "condensed matter"][..],
            &[
                "Units, dimensional analysis, and conservation laws hold in every derivation.",
                "Simulations show numerical convergence and recover known limiting cases.",
                "Measurements carry statistical and systematic uncertainty budgets.",
            ][..],
        ),
        (
            "biology-biomedicine",
            "Biology & Biomedicine",
            "profile-biologist",
            Tier2,
            ProbabilisticAdversarial,
            "Biological and biomedical study design, omics analysis, and clinical evidence review with safety gating.",
            &["biology", "biomedicine", "biomedical", "gene", "genome", "genomics", "protein", "cell", "crispr", "clinical", "disease", "drug", "immunology", "microbiology", "neuroscience", "epidemiology"][..],
            &[
                "Controls, replicates, sample size, and confounders are documented.",
                "Every mechanistic or clinical claim cites primary evidence with its level of support.",
                "Human-subject, biosafety, and dual-use constraints are reviewed before any wet-lab or clinical use.",
            ][..],
        ),
        (
            "chemistry",
            "Chemistry",
            "profile-chemist",
            Tier2,
            EmpiricalTool,
            "Reaction design, computational chemistry, and analytical data review with hazard gating.",
            &["chemistry", "chemical", "reaction", "synthesis", "molecule", "molecular", "catalyst", "catalysis", "solvent", "yield", "spectroscopy", "compound", "polymer", "dft"][..],
            &[
                "Mass and charge balance; identity and purity are supported by analytical data.",
                "Computed results state method, basis set or force field, and validation against experiment.",
                "Reagent hazards, incompatibilities, and controlled-substance rules are checked before any bench work.",
            ][..],
        ),
        (
            "earth-climate",
            "Earth & Climate Science",
            "profile-earth-climate-scientist",
            Tier1,
            EmpiricalTool,
            "Climate, geoscience, and environmental analysis over observational and model data.",
            &["earth", "climate", "emissions", "warming", "weather", "geology", "geoscience", "ocean", "atmosphere", "hydrology", "seismic", "carbon", "environmental", "remote sensing"][..],
            &[
                "Datasets state provenance, coverage, resolution, and bias corrections.",
                "Trends and projections report ensemble or statistical uncertainty against a baseline period.",
                "Attribution claims are checked against natural variability and independent datasets.",
            ][..],
        ),
    ]
    .into_iter()
    .map(|(id, title, profile, default_risk_tier, verifier_tier, description, keywords, rubric)| DomainPack {
        pack_id: id.to_string(),
        name: format!("{title} Pack"),
        domain: id.replace('-', "_"),
        version: "1.0.0".to_string(),
        description: description.to_string(),
        keywords: svec(keywords),
        synthesized: false,
        default_risk_tier,
        verifier_tier,
        rubric: svec(rubric),
        artifacts: vec![
            art("research_spec", "spec", "Question, hypotheses, data sources, and failure criteria", true),
            art("analysis_report", "benchmark", "Analysis or simulation results with uncertainty", true),
            art("verification_report", "test_report", "Independent reproduction and critique resolution", true),
            art("release_dossier", "spec", "Claims, limitations, and risks for human sign-off", true),
        ],
        roles: vec![
            role("domain_scientist", profile, "worker", "Frames the question and runs the analysis", true),
            role("fact_checker", "profile-fact-checker", "verifier", "Verifies data sources and primary citations", true),
            role("critic", "profile-critic", "verifier", "Challenges methods, assumptions, and alternative explanations", true),
        ],
        stages: vec![
            stage("research_design", "Question & Study Design", RiskTier::Tier0, false, false, false, verifier_tier, &["research_spec"], None),
            stage("analysis", "Analysis & Simulation", Tier1, false, true, false, verifier_tier, &["analysis_report"], None),
            stage("verification", "Replication & Adversarial Review", Tier1, false, true, false, verifier_tier, &["verification_report"], None),
            stage("human_approval_gate", "Release & Real-World Use Gate", Tier2, true, true, true, verifier_tier, &["release_dossier"], None),
        ],
        mcp_bindings: vec![],
    })
    .collect()
}

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "that", "this", "into", "onto", "about", "over", "under",
    "have", "has", "had", "are", "was", "were", "will", "would", "can", "could", "should", "our",
    "your", "their", "all", "new", "use", "using", "used", "via", "per", "not", "but", "how",
    "what", "when", "where", "which", "who", "build", "make", "create", "run", "need", "want",
];

fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            if cur.len() >= 2 && !STOPWORDS.contains(&cur.as_str()) {
                tokens.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= 2 && !STOPWORDS.contains(&cur.as_str()) {
        tokens.push(cur);
    }
    tokens
}

fn tokenize_set(text: &str) -> HashSet<String> {
    tokenize(text).into_iter().collect()
}

fn has_phrase_in_text(lower_text: &str, phrase: &str) -> bool {
    let mut start = 0usize;
    while let Some(rel) = lower_text[start..].find(phrase) {
        let pos = start + rel;
        let end = pos + phrase.len();
        let before_ok = lower_text[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let after_ok = lower_text[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = pos + lower_text[pos..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn specialize_cloud_architect(pack: &mut DomainPack, brief: &str) {
    if pack.pack_id != "cloud-platform-iac" {
        return;
    }
    let lower = brief.to_ascii_lowercase();
    let origin_matches = [
        (
            "profile-cloud-aws",
            has_phrase_in_text(&lower, "aws")
                || has_phrase_in_text(&lower, "eks")
                || has_phrase_in_text(&lower, "amazon web services"),
        ),
        (
            "profile-cloud-azure",
            has_phrase_in_text(&lower, "azure")
                || has_phrase_in_text(&lower, "aks")
                || has_phrase_in_text(&lower, "bicep"),
        ),
        (
            "profile-cloud-gcp",
            has_phrase_in_text(&lower, "gcp")
                || has_phrase_in_text(&lower, "gke")
                || has_phrase_in_text(&lower, "google cloud"),
        ),
    ];
    let mut matched_origins = origin_matches.iter().filter(|(_, matched)| *matched);
    let selected = if let Some((profile, _)) = matched_origins.next() {
        if matched_origins.next().is_none() {
            Some(*profile)
        } else {
            None
        }
    } else if has_phrase_in_text(&lower, "cloudflare") {
        Some("profile-edge-cloudflare")
    } else {
        None
    };
    if let Some(profile) = selected
        && let Some(architect) = pack.roles.iter_mut().find(|role| role.role_id == "cloud_arch")
    {
        architect.profile_id = profile.to_string();
    }
}

fn contains_phrase(haystack_norm: &str, phrase: &str) -> bool {
    let p = phrase.trim().to_ascii_lowercase();
    if p.len() < 3 || (!p.contains(' ') && !p.contains('-')) {
        return false;
    }
    haystack_norm.contains(&p)
}

pub fn score_pack(pack: &DomainPack, brief: &str) -> f64 {
    let brief_tokens: HashSet<String> = tokenize_set(brief);
    if brief_tokens.is_empty() {
        return 0.0;
    }
    let brief_lower = brief.to_ascii_lowercase();

    let mut keyword_tokens = HashSet::new();
    let mut phrase_bonus = 0.0_f64;
    for kw in &pack.keywords {
        for tok in tokenize(kw) {
            keyword_tokens.insert(tok);
        }
        if contains_phrase(&brief_lower, kw) {
            phrase_bonus += 0.35;
        }
    }

    let mut identity_tokens = tokenize_set(&pack.pack_id);
    identity_tokens.extend(tokenize(&pack.domain));
    identity_tokens.extend(tokenize(&pack.name));

    let desc_tokens = tokenize_set(&pack.description);

    let mut total = phrase_bonus;
    for tok in &brief_tokens {
        if keyword_tokens.contains(tok) {
            total += 1.0;
        } else if identity_tokens.contains(tok) {
            total += 0.85;
        } else if desc_tokens.contains(tok) {
            total += 0.45;
        }
    }

    (total / brief_tokens.len() as f64).clamp(0.0, 1.0)
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn title_case(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
    }
}

fn infer_verifier_tier(tokens: &HashSet<String>) -> VerifierTier {
    const FORMAL_CUES: &[&str] = &[
        "proof", "prove", "theorem", "lemma", "formal", "lean", "lean4", "verus", "coq",
        "isabelle", "tla", "invariant", "axiom", "smt", "z3", "sat", "sympy",
    ];
    const EMPIRICAL_CUES: &[&str] = &[
        "code", "test", "tests", "sql", "ml", "benchmark", "compile", "script", "controller",
        "sensor", "simulation", "api", "service", "database", "pipeline", "cargo", "pytest",
        "metric", "metrics", "model", "hardware", "firmware", "algorithm", "query",
    ];

    if tokens.iter().any(|t| FORMAL_CUES.contains(&t.as_str())) {
        VerifierTier::HardFormal
    } else if tokens.iter().any(|t| EMPIRICAL_CUES.contains(&t.as_str())) {
        VerifierTier::EmpiricalTool
    } else {
        VerifierTier::ProbabilisticAdversarial
    }
}

fn has_tier2_escalation_cues(tokens: &HashSet<String>) -> bool {
    const TIER2_CUES: &[&str] = &[
        "external",
        "deploy",
        "deployed",
        "deploying",
        "deployment",
        "publish",
        "published",
        "publishing",
        "send",
        "sending",
        "sent",
        "trade",
        "trades",
        "trading",
        "payment",
        "payments",
        "pay",
        "production",
        "prod",
        "delete",
        "deleted",
        "deleting",
        "deletion",
        "live",
        "irreversible",
        "destructive",
        "payout",
    ];
    tokens.iter().any(|t| TIER2_CUES.contains(&t.as_str()))
}

fn choose_stage_for_tool(tool_name: &str, needs_tier2: bool) -> &'static str {
    let lower = tool_name.to_ascii_lowercase();
    let is_read = ["read", "get", "list", "fetch", "search", "query", "inspect"]
        .iter()
        .any(|cue| lower.contains(cue));
    let is_external = [
        "publish", "deploy", "send", "order", "pay", "delete", "write", "submit", "actuate",
    ]
    .iter()
    .any(|cue| lower.contains(cue));

    if is_external && needs_tier2 {
        "human_approval_gate"
    } else if is_read {
        "intake_and_spec"
    } else {
        "verify_and_critique"
    }
}

pub fn synthesize_domain_pack(
    brief: &str,
    available_mcp_tools: &[String],
) -> Result<DomainPack, DomainPackError> {
    if brief.trim().is_empty() {
        return Err(DomainPackError::ValidationFailed(
            "brief must not be empty".to_string(),
        ));
    }

    let ordered_tokens = tokenize(brief);
    let mut all_tokens: Vec<String> = if ordered_tokens.is_empty() {
        brief
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect()
    } else {
        ordered_tokens
    };
    if all_tokens.is_empty() {
        return Err(DomainPackError::ValidationFailed(
            "brief must contain at least one alphanumeric term".to_string(),
        ));
    }

    let mut unique_ordered = Vec::new();
    let mut seen_tok = HashSet::new();
    for tok in all_tokens.drain(..) {
        if seen_tok.insert(tok.clone()) {
            unique_ordered.push(tok);
        }
    }

    let slug_parts: Vec<&str> = unique_ordered.iter().take(4).map(String::as_str).collect();
    let mut pack_id = slugify(&slug_parts.join("-"));
    if pack_id.len() > 48 {
        pack_id.truncate(48);
        while pack_id.ends_with('-') {
            pack_id.pop();
        }
    }
    if pack_id.is_empty() {
        pack_id = "custom-domain".to_string();
    }

    let domain_parts: Vec<&str> = unique_ordered.iter().take(2).map(String::as_str).collect();
    let domain = {
        let joined = domain_parts.join("_");
        if joined.is_empty() {
            "custom_domain".to_string()
        } else {
            joined
        }
    };

    let name = format!(
        "{} Pack",
        slug_parts
            .iter()
            .map(|w| title_case(w))
            .collect::<Vec<_>>()
            .join(" ")
    );

    let token_set: HashSet<String> = unique_ordered.iter().cloned().collect();
    let verifier_tier = infer_verifier_tier(&token_set);
    let needs_tier2 = has_tier2_escalation_cues(&token_set);
    let default_risk_tier = if needs_tier2 {
        RiskTier::Tier2
    } else {
        RiskTier::Tier1
    };

    let cmd_template = match verifier_tier {
        VerifierTier::HardFormal => Some("pdd-prove --plan {{plan_path}}".to_string()),
        VerifierTier::EmpiricalTool => Some(format!(
            "python scripts/verify_{domain}.py --artifact {{{{artifact_path}}}}"
        )),
        VerifierTier::ProbabilisticAdversarial => None,
    };

    let primary_verifier = match verifier_tier {
        VerifierTier::HardFormal => {
            role("prover", "profile-prover", "verifier", "Checks formal invariants and proof obligations", true)
        }
        VerifierTier::EmpiricalTool => {
            role("verifier", "profile-qa-e2e", "verifier", "Executes automated empirical verification checks", true)
        }
        VerifierTier::ProbabilisticAdversarial => {
            role("fact_checker", "profile-fact-checker", "verifier", "Validates evidence and primary source citations", true)
        }
    };

    let mut roles = vec![
        role("lead_architect", "profile-architect", "worker", "Decomposes domain requirements and defines artifact contracts", true),
        primary_verifier,
        role("critic", "profile-critic", "verifier", "Challenges assumptions, edge cases, and failure modes", true),
    ];
    if needs_tier2 {
        roles.push(role(
            "judge",
            "profile-judge",
            "verifier",
            "Arbitrates evidence before escalating to human approval",
            false,
        ));
    }

    let mut artifacts = vec![
        art("domain_spec", "spec", "Scoped problem specification and acceptance criteria", true),
        art("work_output", "other", "Primary deliverable produced in sandbox", true),
        art(
            "verification_report",
            if verifier_tier == VerifierTier::HardFormal {
                "proof_report"
            } else {
                "test_report"
            },
            "Verifier evidence and critique resolution log",
            true,
        ),
    ];
    if needs_tier2 {
        artifacts.push(art(
            "approval_dossier",
            "spec",
            "Risk summary and conformal confidence record for human sign-off",
            true,
        ));
    }

    let mut stages = vec![
        stage(
            "intake_and_spec",
            "Intake & Specification",
            RiskTier::Tier0,
            false,
            false,
            false,
            verifier_tier,
            &["domain_spec"],
            None,
        ),
        stage(
            "sandbox_execution",
            "Sandboxed Execution",
            RiskTier::Tier1,
            false,
            true,
            false,
            verifier_tier,
            &["work_output"],
            None,
        ),
        StageSpec {
            stage: "verify_and_critique".to_string(),
            name: "Verification & Adversarial Critique".to_string(),
            risk_tier: RiskTier::Tier1,
            requires_human_approval: false,
            requires_sprt: true,
            requires_conformal: false,
            verifier_tier,
            required_artifacts: svec(&["verification_report"]),
            verifier_cmd_template: cmd_template,
        },
    ];
    if needs_tier2 {
        stages.push(stage(
            "human_approval_gate",
            "Irreversible Action Approval Gate",
            RiskTier::Tier2,
            true,
            true,
            true,
            verifier_tier,
            &["approval_dossier"],
            None,
        ));
    }

    let mut rubric = vec![
        "Specification defines measurable scope, constraints, and failure criteria.".to_string(),
        match verifier_tier {
            VerifierTier::HardFormal => {
                "Formal invariants pass machine-checked verification without unproven axioms.".to_string()
            }
            VerifierTier::EmpiricalTool => {
                "Automated empirical verification command passes reproducibly in sandbox.".to_string()
            }
            VerifierTier::ProbabilisticAdversarial => {
                "Claims are backed by independent evidence with open critiques resolved.".to_string()
            }
        },
        "Reversible execution stages satisfy SPRT acceptance before advancing.".to_string(),
    ];
    if needs_tier2 {
        rubric.push(
            "Irreversible or external actions pass conformal check and explicit human approval."
                .to_string(),
        );
    }

    let mut mcp_bindings = Vec::new();
    let mut seen_tools = HashSet::new();
    for raw_tool in available_mcp_tools {
        let tool = raw_tool.trim();
        if tool.is_empty() || !seen_tools.insert(tool.to_string()) {
            continue;
        }
        let target_stage = choose_stage_for_tool(tool, needs_tier2);
        let tool_slug = {
            let s = slugify(tool);
            if s.is_empty() {
                "tool".to_string()
            } else {
                s
            }
        };
        mcp_bindings.push(McpBindingSpec {
            binding_id: format!("mcp-{}-{tool_slug}", mcp_bindings.len() + 1),
            tool_name: tool.to_string(),
            stage: target_stage.to_string(),
            purpose: format!("Synthesized binding for tool '{tool}' at stage '{target_stage}'"),
            required: false,
        });
    }

    let keywords: Vec<String> = unique_ordered.into_iter().take(12).collect();
    let pack = DomainPack {
        pack_id,
        name,
        domain,
        version: "0.1.0".to_string(),
        description: format!("Synthesized domain pack bootstrapped from brief: {}", brief.trim()),
        keywords,
        synthesized: true,
        default_risk_tier,
        verifier_tier,
        rubric,
        artifacts,
        roles,
        stages,
        mcp_bindings,
    };
    pack.validate()?;
    Ok(pack)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PackSelection {
    pub pack: DomainPack,
    pub score: f64,
    pub matched_builtin: bool,
}

pub fn select_or_synthesize_pack(
    brief: &str,
    available_mcp_tools: &[String],
    threshold: f64,
) -> Result<PackSelection, DomainPackError> {
    if brief.trim().is_empty() {
        return Err(DomainPackError::ValidationFailed(
            "brief must not be empty".to_string(),
        ));
    }
    if !threshold.is_finite() || threshold <= 0.0 || threshold > 1.0 {
        return Err(DomainPackError::ValidationFailed(
            "threshold must be finite and in (0.0, 1.0]".to_string(),
        ));
    }

    let mut best: Option<(DomainPack, f64)> = None;
    for pack in builtin_domain_packs() {
        let score = score_pack(&pack, brief);
        match &best {
            None => best = Some((pack, score)),
            Some((_, best_score)) if score > *best_score => best = Some((pack, score)),
            _ => {}
        }
    }

    if let Some((mut best_pack, best_score)) = best {
        if best_score >= threshold {
            specialize_cloud_architect(&mut best_pack, brief);
            return Ok(PackSelection {
                pack: best_pack,
                score: best_score,
                matched_builtin: true,
            });
        }
        let synthesized = synthesize_domain_pack(brief, available_mcp_tools)?;
        return Ok(PackSelection {
            pack: synthesized,
            score: best_score,
            matched_builtin: false,
        });
    }

    let synthesized = synthesize_domain_pack(brief, available_mcp_tools)?;
    Ok(PackSelection {
        pack: synthesized,
        score: 0.0,
        matched_builtin: false,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RiskGatePolicy {
    pub tier: RiskTier,
    pub autonomous_allowed: bool,
    pub requires_verifier: bool,
    pub requires_sprt: bool,
    pub requires_conformal: bool,
    pub requires_human_approval: bool,
    pub description: &'static str,
}

pub fn risk_tier_gate_policy(tier: RiskTier) -> RiskGatePolicy {
    match tier {
        RiskTier::Tier0 => RiskGatePolicy {
            tier,
            autonomous_allowed: true,
            requires_verifier: false,
            requires_sprt: false,
            requires_conformal: false,
            requires_human_approval: false,
            description: "Read-only or sandboxed action; autonomous execution allowed.",
        },
        RiskTier::Tier1 => RiskGatePolicy {
            tier,
            autonomous_allowed: false,
            requires_verifier: true,
            requires_sprt: true,
            requires_conformal: false,
            requires_human_approval: false,
            description: "Reversible write action; requires verifier pass and SPRT acceptance.",
        },
        RiskTier::Tier2 => RiskGatePolicy {
            tier,
            autonomous_allowed: false,
            requires_verifier: true,
            requires_sprt: true,
            requires_conformal: true,
            requires_human_approval: true,
            description: "Irreversible or external side-effect; requires verifier pass, SPRT acceptance, non-abstaining conformal check, and human approval.",
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GateEvaluationInput {
    pub tier: RiskTier,
    pub verifier_passed: bool,
    pub sprt_accepted: bool,
    pub conformal_abstain: bool,
    pub conformal_checked: bool,
    pub human_approved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GateEvaluationResult {
    pub allowed: bool,
    pub tier: RiskTier,
    pub blocking_reasons: Vec<String>,
}

pub fn evaluate_risk_gate(input: &GateEvaluationInput) -> GateEvaluationResult {
    let policy = risk_tier_gate_policy(input.tier);
    let mut blocking_reasons = Vec::new();

    if policy.requires_verifier && !input.verifier_passed {
        blocking_reasons.push("verifier check has not passed".to_string());
    }
    if policy.requires_sprt && !input.sprt_accepted {
        blocking_reasons.push("SPRT acceptance criterion not met".to_string());
    }
    if policy.requires_conformal {
        if !input.conformal_checked {
            blocking_reasons.push("conformal prediction check has not run".to_string());
        } else if input.conformal_abstain {
            blocking_reasons.push("conformal predictor abstained due to uncertainty".to_string());
        }
    }
    if policy.requires_human_approval && !input.human_approved {
        blocking_reasons.push("human approval required for Tier 2 gate".to_string());
    }

    GateEvaluationResult {
        allowed: blocking_reasons.is_empty(),
        tier: input.tier,
        blocking_reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_and_error_conversion_work() {
        for tier in [
            VerifierTier::HardFormal,
            VerifierTier::EmpiricalTool,
            VerifierTier::ProbabilisticAdversarial,
        ] {
            assert_eq!(VerifierTier::parse(tier.as_str()), Some(tier));
        }
        assert_eq!(VerifierTier::parse("unknown"), None);

        assert_eq!(RiskTier::Tier0.level(), 0);
        assert_eq!(RiskTier::Tier1.level(), 1);
        assert_eq!(RiskTier::Tier2.level(), 2);
        for rt in [RiskTier::Tier0, RiskTier::Tier1, RiskTier::Tier2] {
            assert_eq!(RiskTier::parse(rt.as_str()), Some(rt));
        }
        assert_eq!(RiskTier::parse("tier3"), None);

        let core_err: CoreError =
            DomainPackError::ValidationFailed("bad pack".to_string()).into();
        assert!(matches!(core_err, CoreError::InvalidArgument(_)));
    }

    #[test]
    fn all_builtin_packs_validate_and_round_trip() {
        let packs = builtin_domain_packs();
        assert_eq!(packs.len(), 20);

        let expected_ids = [
            "software-engineering",
            "quant-finance",
            "growth-seo-content",
            "math-science",
            "data-ml",
            "legal-compliance",
            "security-red-team",
            "product-design",
            "operations-business",
            "academic-research",
            "economics",
            "physics",
            "biology-biomedicine",
            "chemistry",
            "earth-climate",
            "cloud-platform-iac",
            "technical-seo-web-perf",
            "ai-llm-engineering",
            "commerce-enterprise-ops",
            "healthcare-industrial-regulated",
        ];

        let mut seen = HashSet::new();
        for (pack, expected) in packs.iter().zip(expected_ids.iter()) {
            assert_eq!(pack.pack_id, *expected);
            assert!(seen.insert(pack.pack_id.as_str()));
            assert!(!pack.synthesized);
            pack.validate().expect("builtin pack must validate");

            let artifact_keys: HashSet<&str> = pack
                .artifacts
                .iter()
                .map(|a| a.artifact_key.as_str())
                .collect();
            let stage_ids: HashSet<&str> =
                pack.stages.iter().map(|s| s.stage.as_str()).collect();
            for st in &pack.stages {
                for req in &st.required_artifacts {
                    assert!(
                        artifact_keys.contains(req.as_str()),
                        "pack {} stage {} references unknown artifact {}",
                        pack.pack_id,
                        st.stage,
                        req
                    );
                }
            }
            for b in &pack.mcp_bindings {
                assert!(
                    stage_ids.contains(b.stage.as_str()),
                    "pack {} binding {} references unknown stage {}",
                    pack.pack_id,
                    b.binding_id,
                    b.stage
                );
            }

            let json = pack.to_json().expect("json encode");
            let from_json = DomainPack::from_json(&json).expect("json decode");
            assert_eq!(&from_json, pack);

            let toml = pack.to_toml().expect("toml encode");
            let from_toml = DomainPack::from_toml(&toml).expect("toml decode");
            assert_eq!(&from_toml, pack);

            let custom_stages = pack.to_custom_stage_specs();
            assert!(!custom_stages.is_empty());
            assert_eq!(custom_stages.len(), pack.stages.len());
            assert!(custom_stages.iter().any(|s| s.requires_human_approval));
        }
    }

    #[test]
    fn toml_handles_comments_escapes_and_multiline_arrays() {
        let raw = r#"
# Top-level comment
pack_id = "escape-demo" # inline comment
name = "Line1\nLine2\t\"Quoted\" \\ # hash"
domain = "demo"
version = "1.2.3"
description = "Contains\rcarriage return"
keywords = [
    "alpha", # item comment
    "beta \"two\"",
]
synthesized = true
default_risk_tier = "tier2"
verifier_tier = "hard_formal"
rubric = ["Rule #1 passes"]

[[artifacts]]
artifact_key = "report"
kind = "proof_report"
description = "Proof output"
required = true

[[roles]]
role_id = "prover"
profile_id = "profile-prover"
member_role = "verifier"
description = "Verifies proofs"
required = true

[[stages]]
stage = "gate"
name = "Approval Gate"
risk_tier = "tier2"
requires_human_approval = true
requires_sprt = true
requires_conformal = true
verifier_tier = "hard_formal"
required_artifacts = ["report"]
verifier_cmd_template = "lake build \"Main\""
"#;

        let parsed = DomainPack::from_toml(raw).expect("valid toml");
        assert_eq!(parsed.name, "Line1\nLine2\t\"Quoted\" \\ # hash");
        assert_eq!(parsed.description, "Contains\rcarriage return");
        assert_eq!(parsed.keywords, vec!["alpha", "beta \"two\""]);
        assert_eq!(parsed.rubric, vec!["Rule #1 passes"]);
        assert_eq!(
            parsed.stages[0].verifier_cmd_template.as_deref(),
            Some("lake build \"Main\"")
        );

        let reemitted = parsed.to_toml().expect("re-emit toml");
        let reparsed = DomainPack::from_toml(&reemitted).expect("re-parse toml");
        assert_eq!(reparsed, parsed);
    }

    #[test]
    fn toml_rejects_invalid_syntax_with_line_numbers() {
        let bad_section = "pack_id = \"a\"\n[[unknown]]\nfoo = \"bar\"\n";
        let err = DomainPack::from_toml(bad_section).expect_err("unknown section");
        assert!(matches!(err, DomainPackError::TomlParseError { line: 2, .. }));

        let bad_key = "pack_id = \"a\"\nname = \"b\"\nbogus = \"c\"\n";
        let err = DomainPack::from_toml(bad_key).expect_err("unknown key");
        assert!(matches!(err, DomainPackError::TomlParseError { line: 3, .. }));

        let bad_escape = "pack_id = \"bad\\q\"\n";
        let err = DomainPack::from_toml(bad_escape).expect_err("bad escape");
        assert!(matches!(err, DomainPackError::TomlParseError { line: 1, .. }));

        let unclosed_array = "pack_id = \"a\"\nkeywords = [\n  \"one\",\n";
        let err = DomainPack::from_toml(unclosed_array).expect_err("unclosed array");
        assert!(matches!(err, DomainPackError::TomlParseError { line: 2, .. }));
    }

    #[test]
    fn validation_enforces_tier2_and_tier1_invariants() {
        let mut no_human = builtin_domain_packs().remove(0);
        let gate = no_human
            .stages
            .iter_mut()
            .find(|s| s.risk_tier == RiskTier::Tier2)
            .expect("tier2 stage");
        gate.requires_human_approval = false;
        let toml = no_human.to_toml().expect("encode");
        assert!(matches!(
            DomainPack::from_toml(&toml),
            Err(DomainPackError::ValidationFailed(_))
        ));

        let mut no_conformal = builtin_domain_packs().remove(0);
        let gate = no_conformal
            .stages
            .iter_mut()
            .find(|s| s.risk_tier == RiskTier::Tier2)
            .expect("tier2 stage");
        gate.requires_conformal = false;
        assert!(matches!(
            no_conformal.validate(),
            Err(DomainPackError::ValidationFailed(_))
        ));

        let mut no_sprt = builtin_domain_packs().remove(0);
        let st = no_sprt
            .stages
            .iter_mut()
            .find(|s| s.risk_tier == RiskTier::Tier1)
            .expect("tier1 stage");
        st.requires_sprt = false;
        assert!(matches!(
            no_sprt.validate(),
            Err(DomainPackError::ValidationFailed(_))
        ));

        let mut no_tier2_sprt = builtin_domain_packs().remove(0);
        let t2 = no_tier2_sprt
            .stages
            .iter_mut()
            .find(|s| s.risk_tier == RiskTier::Tier2)
            .expect("tier2 stage");
        t2.requires_sprt = false;
        assert!(matches!(
            no_tier2_sprt.validate(),
            Err(DomainPackError::ValidationFailed(_))
        ));
    }

    #[test]
    fn lookup_scoring_matches_all_ten_representative_briefs() {
        let packs = builtin_domain_packs();
        let cases = [
            ("Rust PR", "software-engineering"),
            ("portfolio Sharpe backtest", "quant-finance"),
            ("SEO content funnel", "growth-seo-content"),
            ("Lean 4 theorem", "math-science"),
            ("ML feature drift", "data-ml"),
            ("GDPR contract", "legal-compliance"),
            ("OWASP pentest", "security-red-team"),
            ("Figma onboarding flow", "product-design"),
            ("vendor SLA", "operations-business"),
            ("literature meta-analysis", "academic-research"),
        ];

        for (brief, expected_id) in cases {
            let best = packs
                .iter()
                .map(|p| (p.pack_id.as_str(), score_pack(p, brief)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .expect("non-empty packs");
            assert_eq!(
                best.0, expected_id,
                "brief '{brief}' matched '{}' (score {:.3}) instead of '{expected_id}'",
                best.0, best.1
            );
            assert!(best.1 > 0.5, "expected strong score for '{brief}', got {}", best.1);
        }
    }

    #[test]
    fn science_briefs_select_their_pack_and_matching_profile() {
        for (brief, pack_id, profile) in [
            ("estimate price elasticity with an econometrics regression", "economics", "profile-economist"),
            ("quantum physics particle collision", "physics", "profile-physicist"),
            ("CRISPR gene expression in biomedicine", "biology-biomedicine", "profile-biologist"),
            ("chemistry reaction synthesis yield", "chemistry", "profile-chemist"),
            ("climate emissions warming projection", "earth-climate", "profile-earth-climate-scientist"),
            ("GDPR contract", "legal-compliance", "profile-compliance-auditor"),
            ("Lean 4 theorem", "math-science", "profile-math-researcher"),
        ] {
            let selection = select_or_synthesize_pack(brief, &[], 0.35).expect("select");
            assert!(selection.matched_builtin, "'{brief}' did not match a builtin");
            assert_eq!(selection.pack.pack_id, pack_id, "brief '{brief}'");
            assert!(
                selection.pack.roles.iter().any(|r| r.profile_id == profile),
                "pack {pack_id} lacks role with {profile}"
            );
        }
    }

    #[test]
    fn extended_specialist_briefs_select_their_pack() {
        for (brief, pack_id, profile) in [
            ("Terraform AWS EKS Grafana Prometheus", "cloud-platform-iac", "profile-iac-terraform"),
            ("Core Web Vitals JSON-LD canonical hreflang crawl budget", "technical-seo-web-perf", "profile-technical-seo"),
            ("RAG vector embeddings prompt guardrails eval", "ai-llm-engineering", "profile-llm-ai-engineer"),
            ("Stripe webhook double-entry ledger SAP ERP", "commerce-enterprise-ops", "profile-payments-commerce"),
            ("HL7 FHIR clinical interoperability BIM civil structural", "healthcare-industrial-regulated", "profile-healthcare-clinical"),
        ] {
            let selection = select_or_synthesize_pack(brief, &[], 0.35).expect("select");
            assert!(selection.matched_builtin, "'{brief}' did not match a builtin");
            assert_eq!(selection.pack.pack_id, pack_id, "brief '{brief}'");
            assert!(
                selection.pack.roles.iter().any(|r| r.profile_id == profile),
                "pack {pack_id} lacks role with {profile}"
            );
        }
    }

    #[test]
    fn cloud_pack_selects_an_architect_for_one_provider_and_uses_a_neutral_fallback() {
        for (brief, profile) in [
            ("AWS EKS Terraform", "profile-cloud-aws"),
            ("Amazon Web Services", "profile-cloud-aws"),
            ("Azure Bicep AKS", "profile-cloud-azure"),
            ("Google Cloud", "profile-cloud-gcp"),
            ("Cloudflare CDN Terraform", "profile-edge-cloudflare"),
            ("AWS Azure Terraform", "profile-architect"),
            ("Terraform Kubernetes Grafana", "profile-architect"),
        ] {
            let result = select_or_synthesize_pack(brief, &[], 0.35).expect("select cloud pack");
            assert!(result.matched_builtin, "{brief}");
            assert_eq!(result.pack.pack_id, "cloud-platform-iac", "{brief}");
            let role = result.pack.roles.iter().find(|r| r.role_id == "cloud_arch").unwrap();
            assert_eq!(role.profile_id, profile, "{brief}");
        }
    }

    #[test]
    fn synthesizer_handles_unseen_domains_and_tier_escalation() {
        let tools = vec![
            "sensor_read_ph".to_string(),
            "pump_calibrate".to_string(),
            "sensor_read_ph".to_string(),
        ];
        let selection = select_or_synthesize_pack(
            "hydroponic greenhouse nutrient dosing controller",
            &tools,
            0.35,
        )
        .expect("synthesize pack");

        assert!(!selection.matched_builtin);
        assert!(selection.pack.synthesized);
        assert_eq!(selection.pack.verifier_tier, VerifierTier::EmpiricalTool);
        assert_eq!(selection.pack.mcp_bindings.len(), 2);
        assert_eq!(selection.pack.default_risk_tier, RiskTier::Tier1);
        selection.pack.validate().expect("synthesized valid");

        let toml = selection.pack.to_toml().expect("toml encode");
        assert_eq!(DomainPack::from_toml(&toml).expect("toml decode"), selection.pack);

        let risky = synthesize_domain_pack(
            "deploy live payment webhooks to production and send external receipts",
            &["stripe_send_receipt".to_string()],
        )
        .expect("risky pack");
        assert_eq!(risky.default_risk_tier, RiskTier::Tier2);
        let gate = risky
            .stages
            .iter()
            .find(|s| s.risk_tier == RiskTier::Tier2)
            .expect("tier2 gate");
        assert!(gate.requires_human_approval);
        assert!(gate.requires_conformal);
        assert_eq!(risky.mcp_bindings[0].stage, "human_approval_gate");

        let formal = synthesize_domain_pack("prove invariant theorem in Lean 4", &[])
            .expect("formal pack");
        assert_eq!(formal.verifier_tier, VerifierTier::HardFormal);

        let adversarial =
            synthesize_domain_pack("draft executive brand narrative workshop", &[])
                .expect("adversarial pack");
        assert_eq!(
            adversarial.verifier_tier,
            VerifierTier::ProbabilisticAdversarial
        );

        let matched = select_or_synthesize_pack("Review my Rust PR", &[], 0.35)
            .expect("match builtin");
        assert!(matched.matched_builtin);
        assert_eq!(matched.pack.pack_id, "software-engineering");

        assert!(matches!(
            synthesize_domain_pack("   ", &[]),
            Err(DomainPackError::ValidationFailed(_))
        ));
        assert!(matches!(
            select_or_synthesize_pack("Rust PR", &[], f64::NAN),
            Err(DomainPackError::ValidationFailed(_))
        ));
    }

    #[test]
    fn risk_gate_policy_and_evaluator_enforce_all_tiers() {
        let p0 = risk_tier_gate_policy(RiskTier::Tier0);
        assert!(p0.autonomous_allowed);
        assert!(!p0.requires_verifier && !p0.requires_sprt && !p0.requires_conformal && !p0.requires_human_approval);

        let r0 = evaluate_risk_gate(&GateEvaluationInput {
            tier: RiskTier::Tier0,
            verifier_passed: false,
            sprt_accepted: false,
            conformal_abstain: true,
            conformal_checked: false,
            human_approved: false,
        });
        assert!(r0.allowed);
        assert!(r0.blocking_reasons.is_empty());

        let r1_block = evaluate_risk_gate(&GateEvaluationInput {
            tier: RiskTier::Tier1,
            verifier_passed: true,
            sprt_accepted: false,
            conformal_abstain: true,
            conformal_checked: false,
            human_approved: false,
        });
        assert!(!r1_block.allowed);
        assert_eq!(r1_block.blocking_reasons.len(), 1);

        let r1_ok = evaluate_risk_gate(&GateEvaluationInput {
            tier: RiskTier::Tier1,
            verifier_passed: true,
            sprt_accepted: true,
            conformal_abstain: true,
            conformal_checked: false,
            human_approved: false,
        });
        assert!(r1_ok.allowed);

        let base_t2 = GateEvaluationInput {
            tier: RiskTier::Tier2,
            verifier_passed: true,
            sprt_accepted: true,
            conformal_abstain: false,
            conformal_checked: true,
            human_approved: true,
        };
        assert!(evaluate_risk_gate(&base_t2).allowed);

        let mut fail_verifier = base_t2;
        fail_verifier.verifier_passed = false;
        assert!(!evaluate_risk_gate(&fail_verifier).allowed);

        let mut fail_sprt = base_t2;
        fail_sprt.sprt_accepted = false;
        assert!(!evaluate_risk_gate(&fail_sprt).allowed);

        let mut fail_conformal_unchecked = base_t2;
        fail_conformal_unchecked.conformal_checked = false;
        assert!(!evaluate_risk_gate(&fail_conformal_unchecked).allowed);

        let mut fail_conformal_abstain = base_t2;
        fail_conformal_abstain.conformal_abstain = true;
        assert!(!evaluate_risk_gate(&fail_conformal_abstain).allowed);

        let mut fail_human = base_t2;
        fail_human.human_approved = false;
        assert!(!evaluate_risk_gate(&fail_human).allowed);
    }
}
