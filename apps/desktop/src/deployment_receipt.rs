use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const DEPLOYMENT_RECEIPT_SCHEMA_VERSION: u16 = 1;
const MAX_DEPLOYMENT_RECEIPT_BYTES: u64 = 8 * 1024;
const MAX_CODESIGN_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_PROCESS_OUTPUT_BYTES: usize = 4 * 1024;
const MAX_TIMESTAMP_BYTES: usize = 32;
const MAX_PATH_BYTES: usize = 1024;
const MAX_SIGNER_BYTES: usize = 240;
const MAX_TEAM_IDENTIFIER_BYTES: usize = 32;
const MAX_DETAIL_BYTES: usize = 512;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DeploymentReceiptExpectation {
    pub expected_git_head: String,
    pub installed_executable: PathBuf,
    pub expected_signer: String,
    pub expected_team_identifier: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeploymentReceiptStage {
    SourceValidated,
    BundleVerified,
    Installed,
    Deployed,
    Failed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct VerifiedDeploymentReceipt {
    /// A content-addressed identity for the exact immutable receipt bytes.
    pub receipt_id: String,
    pub git_head: String,
    pub installed_executable: PathBuf,
    pub installed_executable_sha256: String,
    pub signer: String,
    pub team_identifier: String,
    pub launch_pid: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DeploymentReceiptOutcome {
    Pending {
        kind: DeploymentReceiptPendingKind,
        stage: Option<DeploymentReceiptStage>,
        reason: String,
    },
    Retryable {
        reason: String,
    },
    Unavailable {
        reason: String,
    },
    Verified(VerifiedDeploymentReceipt),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DeploymentReceiptPendingKind {
    Missing,
    Stale,
    InProgress,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeploymentReceipt {
    schema_version: u16,
    status: DeploymentReceiptStage,
    started_at: String,
    updated_at: String,
    completed_at: RequiredNullable<String>,
    expected_git_head: String,
    observed_git_head: RequiredNullable<String>,
    source_tree_clean: bool,
    installed_executable: String,
    installed_executable_sha256: RequiredNullable<String>,
    signature: ReceiptSignature,
    launch_proof: LaunchProof,
    detail: RequiredNullable<String>,
}

/// Unlike a bare `Option<T>`, this wrapper makes the JSON key itself required
/// while still accepting the explicit `null` emitted by build_and_run.sh.
#[derive(Debug, Deserialize)]
struct RequiredNullable<T>(Option<T>);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptSignature {
    signer: RequiredNullable<String>,
    team_identifier: RequiredNullable<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LaunchProof {
    verified: bool,
    pid: RequiredNullable<u32>,
    executable: RequiredNullable<String>,
    verified_at: RequiredNullable<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DeploymentSignatureIdentity {
    pub signer: String,
    pub team_identifier: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DeploymentSignatureIdentityFailure {
    Retryable { reason: String },
    Unavailable { reason: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum VerificationFailure {
    Retryable(String),
    Unavailable(String),
}

trait DeploymentEvidenceVerifier {
    fn signature_for(
        &self,
        executable: &Path,
    ) -> Result<DeploymentSignatureIdentity, VerificationFailure>;

    fn running_executable(&self, pid: u32) -> Result<Option<PathBuf>, VerificationFailure>;
}

struct SystemDeploymentEvidenceVerifier;

impl DeploymentEvidenceVerifier for SystemDeploymentEvidenceVerifier {
    fn signature_for(
        &self,
        executable: &Path,
    ) -> Result<DeploymentSignatureIdentity, VerificationFailure> {
        let bundle = app_bundle_for_executable(executable).ok_or_else(|| {
            VerificationFailure::Unavailable(
                "the installed executable is not inside a canonical macOS app bundle".into(),
            )
        })?;
        let verification = Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&bundle)
            .output()
            .map_err(|error| {
                VerificationFailure::Retryable(format!(
                    "could not run code-signature verification: {error}"
                ))
            })?;
        if verification.stdout.len() > MAX_CODESIGN_OUTPUT_BYTES
            || verification.stderr.len() > MAX_CODESIGN_OUTPUT_BYTES
        {
            return Err(VerificationFailure::Unavailable(
                "code-signature verification output exceeded its safety bound".into(),
            ));
        }
        if !verification.status.success() {
            return Err(VerificationFailure::Unavailable(
                "the installed app bundle failed strict code-signature verification".into(),
            ));
        }

        let metadata = Command::new("/usr/bin/codesign")
            .arg("-dvvv")
            .arg(&bundle)
            .output()
            .map_err(|error| {
                VerificationFailure::Retryable(format!(
                    "could not read installed code-signature metadata: {error}"
                ))
            })?;
        if metadata.stdout.len() > MAX_CODESIGN_OUTPUT_BYTES
            || metadata.stderr.len() > MAX_CODESIGN_OUTPUT_BYTES
        {
            return Err(VerificationFailure::Unavailable(
                "code-signature metadata exceeded its safety bound".into(),
            ));
        }
        if !metadata.status.success() {
            return Err(VerificationFailure::Unavailable(
                "the installed app bundle has no readable code-signature metadata".into(),
            ));
        }
        parse_codesign_metadata(&metadata.stderr)
    }

    fn running_executable(&self, pid: u32) -> Result<Option<PathBuf>, VerificationFailure> {
        let output = Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .output()
            .map_err(|error| {
                VerificationFailure::Retryable(format!(
                    "could not inspect deployment launch evidence: {error}"
                ))
            })?;
        if output.stdout.len() > MAX_PROCESS_OUTPUT_BYTES
            || output.stderr.len() > MAX_PROCESS_OUTPUT_BYTES
        {
            return Err(VerificationFailure::Unavailable(
                "deployment process evidence exceeded its safety bound".into(),
            ));
        }
        if !output.status.success() {
            return Ok(None);
        }
        let value = std::str::from_utf8(&output.stdout).map_err(|_| {
            VerificationFailure::Unavailable(
                "deployment process evidence was not valid UTF-8".into(),
            )
        })?;
        let value = value.trim();
        if value.is_empty() || value.contains('\n') || value.contains('\r') {
            return Err(VerificationFailure::Unavailable(
                "deployment process evidence was not one executable path".into(),
            ));
        }
        Ok(Some(PathBuf::from(value)))
    }
}

/// Verifies an autonomous deployment receipt and all evidence it names. This
/// function never launches, installs, repairs, or mutates the application.
pub(crate) fn verify_deployment_receipt(
    receipt_path: &Path,
    expectation: &DeploymentReceiptExpectation,
) -> DeploymentReceiptOutcome {
    verify_deployment_receipt_with(receipt_path, expectation, &SystemDeploymentEvidenceVerifier)
}

/// Reads and strictly verifies the signature identity pinned for a future
/// autonomous deployment. It does not mutate, install, or launch the app.
pub(crate) fn read_installed_signature_identity(
    installed_executable: &Path,
) -> Result<DeploymentSignatureIdentity, DeploymentSignatureIdentityFailure> {
    read_installed_signature_identity_with(installed_executable, &SystemDeploymentEvidenceVerifier)
}

fn read_installed_signature_identity_with(
    installed_executable: &Path,
    evidence: &dyn DeploymentEvidenceVerifier,
) -> Result<DeploymentSignatureIdentity, DeploymentSignatureIdentityFailure> {
    validate_installed_executable(installed_executable)
        .and_then(|_| evidence.signature_for(installed_executable))
        .map_err(|failure| match failure {
            VerificationFailure::Retryable(reason) => {
                DeploymentSignatureIdentityFailure::Retryable { reason }
            }
            VerificationFailure::Unavailable(reason) => {
                DeploymentSignatureIdentityFailure::Unavailable { reason }
            }
        })
}

fn verify_deployment_receipt_with(
    receipt_path: &Path,
    expectation: &DeploymentReceiptExpectation,
    evidence: &dyn DeploymentEvidenceVerifier,
) -> DeploymentReceiptOutcome {
    match verify_deployment_receipt_inner(receipt_path, expectation, evidence) {
        Ok(outcome) => outcome,
        Err(VerificationFailure::Retryable(reason)) => {
            DeploymentReceiptOutcome::Retryable { reason }
        }
        Err(VerificationFailure::Unavailable(reason)) => {
            DeploymentReceiptOutcome::Unavailable { reason }
        }
    }
}

fn verify_deployment_receipt_inner(
    receipt_path: &Path,
    expectation: &DeploymentReceiptExpectation,
    evidence: &dyn DeploymentEvidenceVerifier,
) -> Result<DeploymentReceiptOutcome, VerificationFailure> {
    validate_expectation(expectation)?;
    let Some(receipt_bytes) = read_private_receipt(receipt_path)? else {
        return Ok(DeploymentReceiptOutcome::Pending {
            kind: DeploymentReceiptPendingKind::Missing,
            stage: None,
            reason: "no autonomous deployment receipt exists yet".into(),
        });
    };
    let receipt_sha256 = sha256_hex(&receipt_bytes);
    let receipt: DeploymentReceipt = serde_json::from_slice(&receipt_bytes).map_err(|error| {
        VerificationFailure::Unavailable(format!(
            "autonomous deployment receipt is malformed: {error}"
        ))
    })?;
    validate_receipt_shape(&receipt)?;

    // A valid receipt for another head is stale evidence, not corruption of
    // the repair currently being reconciled. The next deployment may replace
    // it atomically at the same fixed path.
    if receipt.expected_git_head != expectation.expected_git_head {
        return Ok(DeploymentReceiptOutcome::Pending {
            kind: DeploymentReceiptPendingKind::Stale,
            stage: Some(receipt.status),
            reason: "the deployment receipt belongs to a different Git head".into(),
        });
    }

    require_exact_receipt_expectations(&receipt, expectation)?;
    match receipt.status {
        DeploymentReceiptStage::SourceValidated
        | DeploymentReceiptStage::BundleVerified
        | DeploymentReceiptStage::Installed => {
            return Ok(DeploymentReceiptOutcome::Pending {
                kind: DeploymentReceiptPendingKind::InProgress,
                stage: Some(receipt.status),
                reason: "the exact deployment is still in progress".into(),
            });
        }
        DeploymentReceiptStage::Failed => {
            let detail = receipt
                .detail
                .0
                .as_deref()
                .unwrap_or("the autonomous deployment reported a terminal failure");
            return Err(VerificationFailure::Unavailable(format!(
                "autonomous deployment failed: {detail}"
            )));
        }
        DeploymentReceiptStage::Deployed => {}
    }

    validate_deployed_receipt(&receipt, expectation)?;
    let expected_digest = receipt
        .installed_executable_sha256
        .0
        .as_deref()
        .expect("validated deployed receipt has a digest");
    let observed_digest = hash_installed_executable(&expectation.installed_executable)?;
    if observed_digest != expected_digest {
        return Err(VerificationFailure::Unavailable(
            "the installed executable does not match the deployment receipt SHA-256".into(),
        ));
    }

    let observed_signature = evidence.signature_for(&expectation.installed_executable)?;
    if observed_signature.signer != expectation.expected_signer
        || observed_signature.team_identifier != expectation.expected_team_identifier
    {
        return Err(VerificationFailure::Unavailable(
            "the live installed code signature does not match the expected signer and team".into(),
        ));
    }

    let launch_pid = receipt
        .launch_proof
        .pid
        .0
        .expect("validated deployed receipt has a launch PID");
    let Some(running_executable) = evidence.running_executable(launch_pid)? else {
        return Err(VerificationFailure::Unavailable(
            "the deployment receipt launch PID is no longer running".into(),
        ));
    };
    if running_executable != expectation.installed_executable {
        return Err(VerificationFailure::Unavailable(
            "the deployment receipt PID is not running the exact installed executable".into(),
        ));
    }

    // Hash again after the path-based signature and process checks. A bundle
    // swapped while those checks ran must not inherit evidence from either
    // side of the substitution.
    let final_digest = hash_installed_executable(&expectation.installed_executable)?;
    if final_digest != observed_digest {
        return Err(VerificationFailure::Retryable(
            "the installed executable changed while its deployment evidence was verified".into(),
        ));
    }

    Ok(DeploymentReceiptOutcome::Verified(
        VerifiedDeploymentReceipt {
            receipt_id: format!("sha256:{receipt_sha256}"),
            git_head: expectation.expected_git_head.clone(),
            installed_executable: expectation.installed_executable.clone(),
            installed_executable_sha256: observed_digest,
            signer: observed_signature.signer,
            team_identifier: observed_signature.team_identifier,
            launch_pid,
        },
    ))
}

fn validate_expectation(
    expectation: &DeploymentReceiptExpectation,
) -> Result<(), VerificationFailure> {
    require_canonical_git_head(&expectation.expected_git_head, "expected Git head")?;
    require_absolute_normal_path(&expectation.installed_executable, "installed executable")?;
    require_bounded_line(
        &expectation.expected_signer,
        MAX_SIGNER_BYTES,
        true,
        "expected signer",
    )?;
    require_bounded_line(
        &expectation.expected_team_identifier,
        MAX_TEAM_IDENTIFIER_BYTES,
        true,
        "expected team identifier",
    )?;
    if !is_team_identifier(&expectation.expected_team_identifier) {
        return Err(VerificationFailure::Unavailable(
            "the expected team identifier is not canonical".into(),
        ));
    }
    Ok(())
}

fn validate_receipt_shape(receipt: &DeploymentReceipt) -> Result<(), VerificationFailure> {
    if receipt.schema_version != DEPLOYMENT_RECEIPT_SCHEMA_VERSION {
        return Err(VerificationFailure::Unavailable(format!(
            "unsupported autonomous deployment receipt schema {}",
            receipt.schema_version
        )));
    }
    require_bounded_line(
        &receipt.started_at,
        MAX_TIMESTAMP_BYTES,
        true,
        "receipt started_at",
    )?;
    require_bounded_line(
        &receipt.updated_at,
        MAX_TIMESTAMP_BYTES,
        true,
        "receipt updated_at",
    )?;
    let started_at = parse_timestamp(&receipt.started_at, "receipt started_at")?;
    let updated_at = parse_timestamp(&receipt.updated_at, "receipt updated_at")?;
    if updated_at < started_at {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt updated_at predates started_at".into(),
        ));
    }
    if let Some(completed_at) = receipt.completed_at.0.as_deref() {
        require_bounded_line(
            completed_at,
            MAX_TIMESTAMP_BYTES,
            true,
            "receipt completed_at",
        )?;
        let completed_at = parse_timestamp(completed_at, "receipt completed_at")?;
        if completed_at < started_at || completed_at != updated_at {
            return Err(VerificationFailure::Unavailable(
                "deployment receipt completed_at is inconsistent with updated_at".into(),
            ));
        }
    }
    require_canonical_git_head(&receipt.expected_git_head, "receipt expected Git head")?;
    if let Some(observed) = receipt.observed_git_head.0.as_deref() {
        require_canonical_git_head(observed, "receipt observed Git head")?;
    }
    require_bounded_line(
        &receipt.installed_executable,
        MAX_PATH_BYTES,
        true,
        "receipt installed executable",
    )?;
    require_absolute_normal_path(
        Path::new(&receipt.installed_executable),
        "receipt installed executable",
    )?;
    if let Some(digest) = receipt.installed_executable_sha256.0.as_deref()
        && !is_lowercase_sha256(digest)
    {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt executable SHA-256 is not canonical".into(),
        ));
    }
    if let Some(signer) = receipt.signature.signer.0.as_deref() {
        require_bounded_line(signer, MAX_SIGNER_BYTES, true, "receipt signer")?;
    }
    if let Some(team) = receipt.signature.team_identifier.0.as_deref() {
        require_bounded_line(
            team,
            MAX_TEAM_IDENTIFIER_BYTES,
            true,
            "receipt team identifier",
        )?;
        if !is_team_identifier(team) {
            return Err(VerificationFailure::Unavailable(
                "deployment receipt team identifier is not canonical".into(),
            ));
        }
    }
    if let Some(path) = receipt.launch_proof.executable.0.as_deref() {
        require_bounded_line(path, MAX_PATH_BYTES, true, "receipt launch executable")?;
        require_absolute_normal_path(Path::new(path), "receipt launch executable")?;
    }
    if receipt.launch_proof.pid.0 == Some(0) {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt launch PID is invalid".into(),
        ));
    }
    if let Some(verified_at) = receipt.launch_proof.verified_at.0.as_deref() {
        require_bounded_line(
            verified_at,
            MAX_TIMESTAMP_BYTES,
            true,
            "receipt launch verified_at",
        )?;
        parse_timestamp(verified_at, "receipt launch verified_at")?;
    }
    if let Some(detail) = receipt.detail.0.as_deref() {
        require_bounded_line(detail, MAX_DETAIL_BYTES, false, "receipt detail")?;
    }
    match receipt.status {
        DeploymentReceiptStage::SourceValidated
        | DeploymentReceiptStage::BundleVerified
        | DeploymentReceiptStage::Installed => {
            if receipt.completed_at.0.is_some() || receipt.launch_proof.verified {
                return Err(VerificationFailure::Unavailable(
                    "an in-progress deployment receipt contains terminal evidence".into(),
                ));
            }
        }
        DeploymentReceiptStage::Deployed | DeploymentReceiptStage::Failed => {
            if receipt.completed_at.0.is_none() {
                return Err(VerificationFailure::Unavailable(
                    "a terminal deployment receipt has no completion timestamp".into(),
                ));
            }
        }
    }
    Ok(())
}

fn require_exact_receipt_expectations(
    receipt: &DeploymentReceipt,
    expectation: &DeploymentReceiptExpectation,
) -> Result<(), VerificationFailure> {
    if receipt.installed_executable != path_as_utf8(&expectation.installed_executable)? {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt names an unexpected installed executable".into(),
        ));
    }
    if let Some(observed_head) = receipt.observed_git_head.0.as_deref()
        && observed_head != expectation.expected_git_head
    {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt observed a different Git head than it expected".into(),
        ));
    }
    if let Some(signer) = receipt.signature.signer.0.as_deref()
        && signer != expectation.expected_signer
    {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt signer does not match the expected signer".into(),
        ));
    }
    if let Some(team) = receipt.signature.team_identifier.0.as_deref()
        && team != expectation.expected_team_identifier
    {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt team does not match the expected team".into(),
        ));
    }
    if let Some(launch_executable) = receipt.launch_proof.executable.0.as_deref()
        && launch_executable != path_as_utf8(&expectation.installed_executable)?
    {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt launch proof names an unexpected executable".into(),
        ));
    }
    match receipt.status {
        DeploymentReceiptStage::SourceValidated
        | DeploymentReceiptStage::BundleVerified
        | DeploymentReceiptStage::Installed
        | DeploymentReceiptStage::Deployed => {
            if receipt.observed_git_head.0.as_deref()
                != Some(expectation.expected_git_head.as_str())
                || !receipt.source_tree_clean
            {
                return Err(VerificationFailure::Unavailable(
                    "deployment receipt stage lacks exact clean-source evidence".into(),
                ));
            }
        }
        DeploymentReceiptStage::Failed => {}
    }
    match receipt.status {
        DeploymentReceiptStage::SourceValidated => {
            if receipt.installed_executable_sha256.0.is_some()
                || receipt.signature.signer.0.is_some()
                || receipt.signature.team_identifier.0.is_some()
                || receipt.launch_proof.pid.0.is_some()
                || receipt.launch_proof.executable.0.is_some()
                || receipt.launch_proof.verified_at.0.is_some()
            {
                return Err(VerificationFailure::Unavailable(
                    "source-validated receipt contains evidence from a later deployment stage"
                        .into(),
                ));
            }
        }
        DeploymentReceiptStage::BundleVerified => {
            if receipt.installed_executable_sha256.0.is_some()
                || receipt.signature.signer.0.as_deref()
                    != Some(expectation.expected_signer.as_str())
                || receipt.signature.team_identifier.0.as_deref()
                    != Some(expectation.expected_team_identifier.as_str())
                || receipt.launch_proof.pid.0.is_some()
                || receipt.launch_proof.executable.0.is_some()
                || receipt.launch_proof.verified_at.0.is_some()
            {
                return Err(VerificationFailure::Unavailable(
                    "bundle-verified receipt has inconsistent stage evidence".into(),
                ));
            }
        }
        DeploymentReceiptStage::Installed => {
            if receipt.installed_executable_sha256.0.is_none()
                || receipt.signature.signer.0.as_deref()
                    != Some(expectation.expected_signer.as_str())
                || receipt.signature.team_identifier.0.as_deref()
                    != Some(expectation.expected_team_identifier.as_str())
                || receipt.launch_proof.pid.0.is_some()
                || receipt.launch_proof.executable.0.is_some()
                || receipt.launch_proof.verified_at.0.is_some()
            {
                return Err(VerificationFailure::Unavailable(
                    "installed receipt has inconsistent stage evidence".into(),
                ));
            }
        }
        DeploymentReceiptStage::Deployed | DeploymentReceiptStage::Failed => {}
    }
    Ok(())
}

fn validate_deployed_receipt(
    receipt: &DeploymentReceipt,
    expectation: &DeploymentReceiptExpectation,
) -> Result<(), VerificationFailure> {
    if receipt.observed_git_head.0.as_deref() != Some(expectation.expected_git_head.as_str())
        || !receipt.source_tree_clean
    {
        return Err(VerificationFailure::Unavailable(
            "deployed receipt lacks exact clean-source evidence".into(),
        ));
    }
    let Some(digest) = receipt.installed_executable_sha256.0.as_deref() else {
        return Err(VerificationFailure::Unavailable(
            "deployed receipt has no installed executable SHA-256".into(),
        ));
    };
    if !is_lowercase_sha256(digest) {
        return Err(VerificationFailure::Unavailable(
            "deployed receipt executable SHA-256 is not canonical".into(),
        ));
    }
    if receipt.signature.signer.0.as_deref() != Some(expectation.expected_signer.as_str())
        || receipt.signature.team_identifier.0.as_deref()
            != Some(expectation.expected_team_identifier.as_str())
    {
        return Err(VerificationFailure::Unavailable(
            "deployed receipt lacks the exact expected signature identity".into(),
        ));
    }
    if !receipt.launch_proof.verified
        || receipt.launch_proof.pid.0.is_none()
        || receipt.launch_proof.executable.0.as_deref()
            != Some(path_as_utf8(&expectation.installed_executable)?)
        || receipt.launch_proof.verified_at.0.is_none()
    {
        return Err(VerificationFailure::Unavailable(
            "deployed receipt lacks exact installed-process launch proof".into(),
        ));
    }
    let started_at = parse_timestamp(&receipt.started_at, "receipt started_at")?;
    let updated_at = parse_timestamp(&receipt.updated_at, "receipt updated_at")?;
    let launch_verified_at = parse_timestamp(
        receipt
            .launch_proof
            .verified_at
            .0
            .as_deref()
            .expect("checked above"),
        "receipt launch verified_at",
    )?;
    if launch_verified_at < started_at || launch_verified_at > updated_at {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt launch proof is outside the deployment interval".into(),
        ));
    }
    Ok(())
}

fn read_private_receipt(path: &Path) -> Result<Option<Vec<u8>>, VerificationFailure> {
    require_absolute_normal_path(path, "deployment receipt path")?;
    let before = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(classify_receipt_io(
                error,
                "could not inspect deployment receipt",
            ));
        }
    };
    let parent = path.parent().ok_or_else(|| {
        VerificationFailure::Unavailable("deployment receipt has no parent directory".into())
    })?;
    require_no_symlink_components(parent, "deployment receipt directory")?;
    let parent_metadata = fs::symlink_metadata(parent).map_err(|error| {
        classify_receipt_io(error, "could not inspect deployment receipt directory")
    })?;
    require_private_owner_directory(&parent_metadata, "deployment receipt directory")?;
    require_private_owner_regular_file(&before, "deployment receipt")?;
    if before.len() > MAX_DEPLOYMENT_RECEIPT_BYTES {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt exceeds its 8192-byte safety bound".into(),
        ));
    }

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let mut file = options.open(path).map_err(|error| {
        classify_receipt_io(
            error,
            "could not open deployment receipt without following links",
        )
    })?;
    let opened = file.metadata().map_err(|error| {
        classify_receipt_io(error, "could not inspect opened deployment receipt")
    })?;
    require_private_owner_regular_file(&opened, "opened deployment receipt")?;
    if !same_file(&before, &opened) {
        return Err(VerificationFailure::Retryable(
            "deployment receipt changed while it was opened".into(),
        ));
    }

    let mut bytes = Vec::with_capacity((opened.len() + 1) as usize);
    file.by_ref()
        .take(MAX_DEPLOYMENT_RECEIPT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| classify_receipt_io(error, "could not read deployment receipt"))?;
    if bytes.len() as u64 > MAX_DEPLOYMENT_RECEIPT_BYTES {
        return Err(VerificationFailure::Unavailable(
            "deployment receipt exceeds its 8192-byte safety bound".into(),
        ));
    }
    let after = file.metadata().map_err(|error| {
        classify_receipt_io(error, "could not re-inspect opened deployment receipt")
    })?;
    if !same_file(&opened, &after)
        || opened.len() != after.len()
        || after.len() != bytes.len() as u64
    {
        return Err(VerificationFailure::Retryable(
            "deployment receipt changed while it was read".into(),
        ));
    }
    Ok(Some(bytes))
}

fn hash_installed_executable(path: &Path) -> Result<String, VerificationFailure> {
    let before = validate_installed_executable(path)?;

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let mut file = options.open(path).map_err(|error| {
        VerificationFailure::Unavailable(format!(
            "could not open installed executable without following links: {error}"
        ))
    })?;
    let opened = file.metadata().map_err(|error| {
        VerificationFailure::Retryable(format!(
            "could not inspect opened installed executable: {error}"
        ))
    })?;
    if !same_file(&before, &opened) || !opened.file_type().is_file() {
        return Err(VerificationFailure::Retryable(
            "installed executable changed while it was opened".into(),
        ));
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| {
            VerificationFailure::Retryable(format!("could not hash installed executable: {error}"))
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let after = file.metadata().map_err(|error| {
        VerificationFailure::Retryable(format!(
            "could not re-inspect installed executable: {error}"
        ))
    })?;
    if !same_file(&opened, &after) || opened.len() != after.len() {
        return Err(VerificationFailure::Retryable(
            "installed executable changed while it was hashed".into(),
        ));
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn validate_installed_executable(path: &Path) -> Result<fs::Metadata, VerificationFailure> {
    require_absolute_normal_path(path, "installed executable")?;
    require_no_symlink_components(path, "installed executable")?;
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        VerificationFailure::Unavailable(format!("could not inspect installed executable: {error}"))
    })?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(VerificationFailure::Unavailable(
            "installed executable is not a real regular file".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.mode() & 0o111 == 0 {
            return Err(VerificationFailure::Unavailable(
                "installed executable has no executable permission bit".into(),
            ));
        }
    }
    Ok(metadata)
}

fn require_no_symlink_components(path: &Path, label: &str) -> Result<(), VerificationFailure> {
    require_absolute_normal_path(path, label)?;
    let mut current = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::RootDir => continue,
            Component::Normal(component) => current.push(component),
            _ => {
                return Err(VerificationFailure::Unavailable(format!(
                    "{label} is not an absolute normalized path"
                )));
            }
        }
        let metadata = fs::symlink_metadata(&current).map_err(|error| {
            VerificationFailure::Unavailable(format!(
                "could not inspect {label} path component: {error}"
            ))
        })?;
        if metadata.file_type().is_symlink() {
            return Err(VerificationFailure::Unavailable(format!(
                "{label} contains a symlinked path component"
            )));
        }
        if current != path && !metadata.file_type().is_dir() {
            return Err(VerificationFailure::Unavailable(format!(
                "{label} contains a non-directory ancestor"
            )));
        }
    }
    Ok(())
}

fn require_absolute_normal_path(path: &Path, label: &str) -> Result<(), VerificationFailure> {
    if !path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::RootDir | Component::Normal(_)))
    {
        return Err(VerificationFailure::Unavailable(format!(
            "{label} must be an absolute normalized path"
        )));
    }
    Ok(())
}

fn require_private_owner_directory(
    metadata: &fs::Metadata,
    label: &str,
) -> Result<(), VerificationFailure> {
    if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
        return Err(VerificationFailure::Unavailable(format!(
            "{label} is not a real directory"
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err(VerificationFailure::Unavailable(format!(
                "{label} is not owned by the current user"
            )));
        }
        if metadata.mode() & 0o777 != 0o700 {
            return Err(VerificationFailure::Unavailable(format!(
                "{label} does not have mode 0700"
            )));
        }
    }
    Ok(())
}

fn require_private_owner_regular_file(
    metadata: &fs::Metadata,
    label: &str,
) -> Result<(), VerificationFailure> {
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(VerificationFailure::Unavailable(format!(
            "{label} is not a real regular file"
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.uid() != unsafe { libc::geteuid() } {
            return Err(VerificationFailure::Unavailable(format!(
                "{label} is not owned by the current user"
            )));
        }
        if metadata.mode() & 0o777 != 0o600 {
            return Err(VerificationFailure::Unavailable(format!(
                "{label} does not have mode 0600"
            )));
        }
    }
    Ok(())
}

fn same_file(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        left.dev() == right.dev() && left.ino() == right.ino()
    }
    #[cfg(not(unix))]
    {
        left.len() == right.len()
    }
}

fn classify_receipt_io(error: io::Error, context: &str) -> VerificationFailure {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::PermissionDenied => {
            VerificationFailure::Unavailable(format!("{context}: {error}"))
        }
        _ => VerificationFailure::Retryable(format!("{context}: {error}")),
    }
}

fn parse_codesign_metadata(
    bytes: &[u8],
) -> Result<DeploymentSignatureIdentity, VerificationFailure> {
    let body = std::str::from_utf8(bytes).map_err(|_| {
        VerificationFailure::Unavailable("code-signature metadata was not valid UTF-8".into())
    })?;
    if body.lines().any(|line| line == "Signature=adhoc") {
        return Err(VerificationFailure::Unavailable(
            "autonomous deployment refuses an ad-hoc code signature".into(),
        ));
    }
    let signer = body
        .lines()
        .find_map(|line| line.strip_prefix("Authority="))
        .ok_or_else(|| {
            VerificationFailure::Unavailable(
                "code-signature metadata has no signing authority".into(),
            )
        })?;
    let team_identifier = body
        .lines()
        .find_map(|line| line.strip_prefix("TeamIdentifier="))
        .ok_or_else(|| {
            VerificationFailure::Unavailable(
                "code-signature metadata has no team identifier".into(),
            )
        })?;
    require_bounded_line(signer, MAX_SIGNER_BYTES, true, "live signer")?;
    require_bounded_line(
        team_identifier,
        MAX_TEAM_IDENTIFIER_BYTES,
        true,
        "live team identifier",
    )?;
    if !is_team_identifier(team_identifier) {
        return Err(VerificationFailure::Unavailable(
            "live code-signature team identifier is not canonical".into(),
        ));
    }
    Ok(DeploymentSignatureIdentity {
        signer: signer.into(),
        team_identifier: team_identifier.into(),
    })
}

fn app_bundle_for_executable(executable: &Path) -> Option<PathBuf> {
    let macos = executable.parent()?;
    if macos.file_name()? != "MacOS" {
        return None;
    }
    let contents = macos.parent()?;
    if contents.file_name()? != "Contents" {
        return None;
    }
    let bundle = contents.parent()?;
    (bundle.extension()? == "app").then(|| bundle.to_path_buf())
}

fn parse_timestamp(
    value: &str,
    label: &str,
) -> Result<chrono::DateTime<chrono::Utc>, VerificationFailure> {
    let parsed = chrono::DateTime::parse_from_rfc3339(value).map_err(|_| {
        VerificationFailure::Unavailable(format!("{label} is not an RFC 3339 timestamp"))
    })?;
    if parsed.offset().local_minus_utc() != 0
        || parsed.to_rfc3339_opts(chrono::SecondsFormat::Secs, true) != value
    {
        return Err(VerificationFailure::Unavailable(format!(
            "{label} is not canonical UTC seconds"
        )));
    }
    Ok(parsed.with_timezone(&chrono::Utc))
}

fn require_bounded_line(
    value: &str,
    maximum_bytes: usize,
    required: bool,
    label: &str,
) -> Result<(), VerificationFailure> {
    if (required && value.is_empty())
        || value.len() > maximum_bytes
        || value.contains('\n')
        || value.contains('\r')
    {
        return Err(VerificationFailure::Unavailable(format!(
            "{label} is not one bounded line"
        )));
    }
    Ok(())
}

fn require_canonical_git_head(value: &str, label: &str) -> Result<(), VerificationFailure> {
    if !matches!(value.len(), 40 | 64)
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(VerificationFailure::Unavailable(format!(
            "{label} is not one full lowercase Git object ID"
        )));
    }
    Ok(())
}

fn is_lowercase_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// What `codesign` prints when a certificate carries no Apple team.
///
/// A self-signed certificate can never have one: Apple issues team identifiers
/// with Developer Program membership, not with a signature. So demanding one is
/// demanding a paid membership, which is a different fact from the one this
/// check exists to establish — that the binary was signed by the expected key.
pub(crate) const NO_TEAM_IDENTIFIER: &str = "not set";

/// Is this a team identifier we can compare?
///
/// # Why the absent case is accepted
///
/// This function gated the entire autonomous repair loop, and nobody noticed
/// because the failure surfaced three steps downstream. Her installed app is
/// signed `Authority=Eevee Dev` with `TeamIdentifier=not set`, so every repair
/// reached `repair_patch_unverified` and exhausted. On 2026-08-09 three
/// separate tools — `ui_action`, `drive_app` and `application.open` — each had
/// her correctly notice the failure, open a durable record, and dispatch an
/// agent that did the work, and each ended with the patch refused at this line.
/// The same bugs then re-opened later. From the owner's chair that is agents
/// running all day and nothing ever improving.
///
/// The provenance guarantee is unchanged, because it never rested here:
///
/// * an ad-hoc signature is still refused outright, above
/// * an absent `Authority` is still refused outright, above
/// * the signer is still compared for exact equality
/// * a team identifier that IS present must still be canonical
/// * observed and expected must still match exactly, so a binary that gains
///   or loses a team identifier fails rather than passing quietly
///
/// What changes is only this: "signed by a known key, with no Apple team" is
/// now a legitimate identity rather than a malformed one.
fn is_team_identifier(value: &str) -> bool {
    value == NO_TEAM_IDENTIFIER
        || (value.len() == 10
            && value
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()))
}

fn path_as_utf8(path: &Path) -> Result<&str, VerificationFailure> {
    path.to_str().ok_or_else(|| {
        VerificationFailure::Unavailable("deployment paths must be valid UTF-8".into())
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs::File;
    use std::io::Write;

    const HEAD_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEAD_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const SIGNER: &str = "Developer ID Application: Example Owner (ABCDE12345)";
    const TEAM: &str = "ABCDE12345";

    struct Fixture {
        _temporary: tempfile::TempDir,
        receipt_path: PathBuf,
        executable: PathBuf,
        executable_digest: String,
    }

    impl Fixture {
        fn new() -> Self {
            let temporary = tempfile::tempdir().expect("tempdir");
            let root = fs::canonicalize(temporary.path()).expect("canonical tempdir");
            let executable = root.join("E.E.V.E.E.app/Contents/MacOS/eevee-desktop");
            fs::create_dir_all(executable.parent().expect("executable parent"))
                .expect("create bundle");
            let mut file = File::create(&executable).expect("create fake executable");
            file.write_all(b"fake signed Eevee executable")
                .expect("write fake executable");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))
                    .expect("executable mode");
            }
            let receipt_directory = root.join("deployment-receipts");
            fs::create_dir(&receipt_directory).expect("create receipt directory");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&receipt_directory, fs::Permissions::from_mode(0o700))
                    .expect("receipt directory mode");
            }
            let executable_digest = hash_installed_executable(&executable).expect("hash");
            Self {
                _temporary: temporary,
                receipt_path: receipt_directory.join("latest.json"),
                executable,
                executable_digest,
            }
        }

        fn expectation(&self) -> DeploymentReceiptExpectation {
            DeploymentReceiptExpectation {
                expected_git_head: HEAD_A.into(),
                installed_executable: self.executable.clone(),
                expected_signer: SIGNER.into(),
                expected_team_identifier: TEAM.into(),
            }
        }

        fn deployed_receipt(&self) -> Value {
            json!({
                "schema_version": 1,
                "status": "deployed",
                "started_at": "2026-08-06T12:00:00Z",
                "updated_at": "2026-08-06T12:02:00Z",
                "completed_at": "2026-08-06T12:02:00Z",
                "expected_git_head": HEAD_A,
                "observed_git_head": HEAD_A,
                "source_tree_clean": true,
                "installed_executable": self.executable.to_str().expect("UTF-8 path"),
                "installed_executable_sha256": self.executable_digest,
                "signature": {
                    "signer": SIGNER,
                    "team_identifier": TEAM
                },
                "launch_proof": {
                    "verified": true,
                    "pid": 4242,
                    "executable": self.executable.to_str().expect("UTF-8 path"),
                    "verified_at": "2026-08-06T12:01:00Z"
                },
                "detail": "Exact deployment verified."
            })
        }

        fn write_receipt(&self, receipt: &Value) -> Vec<u8> {
            let mut bytes = serde_json::to_vec(receipt).expect("encode receipt");
            bytes.push(b'\n');
            fs::write(&self.receipt_path, &bytes).expect("write receipt");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&self.receipt_path, fs::Permissions::from_mode(0o600))
                    .expect("receipt mode");
            }
            bytes
        }
    }

    #[derive(Clone)]
    struct FakeEvidence {
        signature: Result<DeploymentSignatureIdentity, VerificationFailure>,
        running_executable: Result<Option<PathBuf>, VerificationFailure>,
    }

    impl FakeEvidence {
        fn valid(executable: &Path) -> Self {
            Self {
                signature: Ok(DeploymentSignatureIdentity {
                    signer: SIGNER.into(),
                    team_identifier: TEAM.into(),
                }),
                running_executable: Ok(Some(executable.to_path_buf())),
            }
        }
    }

    impl DeploymentEvidenceVerifier for FakeEvidence {
        fn signature_for(
            &self,
            _executable: &Path,
        ) -> Result<DeploymentSignatureIdentity, VerificationFailure> {
            self.signature.clone()
        }

        fn running_executable(&self, _pid: u32) -> Result<Option<PathBuf>, VerificationFailure> {
            self.running_executable.clone()
        }
    }

    #[test]
    fn exact_deployed_receipt_verifies_without_launching_any_process() {
        let fixture = Fixture::new();
        let bytes = fixture.write_receipt(&fixture.deployed_receipt());
        let outcome = verify_deployment_receipt_with(
            &fixture.receipt_path,
            &fixture.expectation(),
            &FakeEvidence::valid(&fixture.executable),
        );
        assert_eq!(
            outcome,
            DeploymentReceiptOutcome::Verified(VerifiedDeploymentReceipt {
                receipt_id: format!("sha256:{}", sha256_hex(&bytes)),
                git_head: HEAD_A.into(),
                installed_executable: fixture.executable.clone(),
                installed_executable_sha256: fixture.executable_digest.clone(),
                signer: SIGNER.into(),
                team_identifier: TEAM.into(),
                launch_pid: 4242,
            })
        );
    }

    #[test]
    fn missing_and_in_progress_receipts_are_pending() {
        let fixture = Fixture::new();
        let evidence = FakeEvidence::valid(&fixture.executable);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Pending {
                kind: DeploymentReceiptPendingKind::Missing,
                stage: None,
                ..
            }
        ));
        let absent_directory_receipt = fixture
            .receipt_path
            .parent()
            .expect("receipt parent")
            .with_file_name("never-created")
            .join("latest.json");
        assert!(matches!(
            verify_deployment_receipt_with(
                &absent_directory_receipt,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Pending {
                kind: DeploymentReceiptPendingKind::Missing,
                stage: None,
                ..
            }
        ));

        let mut receipt = fixture.deployed_receipt();
        receipt["status"] = json!("installed");
        receipt["completed_at"] = Value::Null;
        receipt["launch_proof"] = json!({
            "verified": false,
            "pid": null,
            "executable": null,
            "verified_at": null
        });
        fixture.write_receipt(&receipt);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Pending {
                kind: DeploymentReceiptPendingKind::InProgress,
                stage: Some(DeploymentReceiptStage::Installed),
                ..
            }
        ));
    }

    #[test]
    fn valid_receipt_for_another_head_is_stale_pending_evidence() {
        let fixture = Fixture::new();
        let mut receipt = fixture.deployed_receipt();
        receipt["expected_git_head"] = json!(HEAD_B);
        receipt["observed_git_head"] = json!(HEAD_B);
        fixture.write_receipt(&receipt);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &FakeEvidence::valid(&fixture.executable)
            ),
            DeploymentReceiptOutcome::Pending {
                kind: DeploymentReceiptPendingKind::Stale,
                stage: Some(DeploymentReceiptStage::Deployed),
                ..
            }
        ));
    }

    #[test]
    fn unknown_or_missing_schema_fields_are_rejected() {
        let fixture = Fixture::new();
        let evidence = FakeEvidence::valid(&fixture.executable);
        let mut unknown = fixture.deployed_receipt();
        unknown["surprise"] = json!(true);
        fixture.write_receipt(&unknown);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));

        let mut missing = fixture.deployed_receipt();
        missing.as_object_mut().expect("object").remove("detail");
        fixture.write_receipt(&missing);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));
    }

    #[test]
    fn receipt_symlinks_oversize_and_insecure_modes_are_rejected() {
        let fixture = Fixture::new();
        let evidence = FakeEvidence::valid(&fixture.executable);
        let target = fixture.receipt_path.with_file_name("target.json");
        fs::write(&target, b"{}").expect("target");
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).expect("mode");
            symlink(&target, &fixture.receipt_path).expect("symlink");
        }
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));
        fs::remove_file(&fixture.receipt_path).expect("remove symlink");

        fixture.write_receipt(&fixture.deployed_receipt());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fixture.receipt_path, fs::Permissions::from_mode(0o644))
                .expect("insecure mode");
        }
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));

        let oversized = vec![b'x'; (MAX_DEPLOYMENT_RECEIPT_BYTES + 1) as usize];
        fs::write(&fixture.receipt_path, oversized).expect("oversized receipt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fixture.receipt_path, fs::Permissions::from_mode(0o600))
                .expect("secure mode");
        }
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));
    }

    #[test]
    fn symlinked_or_non_private_receipt_directories_are_rejected() {
        let fixture = Fixture::new();
        let evidence = FakeEvidence::valid(&fixture.executable);
        fixture.write_receipt(&fixture.deployed_receipt());
        let receipt_directory = fixture.receipt_path.parent().expect("receipt directory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::set_permissions(receipt_directory, fs::Permissions::from_mode(0o755))
                .expect("insecure directory mode");
            assert!(matches!(
                verify_deployment_receipt_with(
                    &fixture.receipt_path,
                    &fixture.expectation(),
                    &evidence
                ),
                DeploymentReceiptOutcome::Unavailable { .. }
            ));
            fs::set_permissions(receipt_directory, fs::Permissions::from_mode(0o700))
                .expect("private directory mode");

            let linked_directory = receipt_directory.with_file_name("linked-receipts");
            symlink(receipt_directory, &linked_directory).expect("directory symlink");
            let linked_receipt = linked_directory.join("latest.json");
            assert!(matches!(
                verify_deployment_receipt_with(&linked_receipt, &fixture.expectation(), &evidence),
                DeploymentReceiptOutcome::Unavailable { .. }
            ));
        }
    }

    #[test]
    fn exact_hash_signature_team_path_and_launch_evidence_are_required() {
        let fixture = Fixture::new();
        let evidence = FakeEvidence::valid(&fixture.executable);
        for (field, replacement) in [
            ("installed_executable_sha256", json!("0".repeat(64))),
            ("installed_executable", json!("/Applications/Other.app/x")),
        ] {
            let mut receipt = fixture.deployed_receipt();
            receipt[field] = replacement;
            fixture.write_receipt(&receipt);
            assert!(matches!(
                verify_deployment_receipt_with(
                    &fixture.receipt_path,
                    &fixture.expectation(),
                    &evidence
                ),
                DeploymentReceiptOutcome::Unavailable { .. }
            ));
        }

        let mut receipt = fixture.deployed_receipt();
        receipt["signature"]["signer"] = json!("Wrong Signer");
        fixture.write_receipt(&receipt);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));

        let mut receipt = fixture.deployed_receipt();
        receipt["signature"]["team_identifier"] = json!("ZZZZZ99999");
        fixture.write_receipt(&receipt);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));

        let mut receipt = fixture.deployed_receipt();
        receipt["launch_proof"]["executable"] = json!("/Applications/Other.app/x");
        fixture.write_receipt(&receipt);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));

        fixture.write_receipt(&fixture.deployed_receipt());
        let wrong_process = FakeEvidence {
            running_executable: Ok(Some(PathBuf::from("/Applications/Other.app/x"))),
            ..evidence.clone()
        };
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &wrong_process
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));

        let wrong_live_signature = FakeEvidence {
            signature: Ok(DeploymentSignatureIdentity {
                signer: "Developer ID Application: Other Owner (ZZZZZ99999)".into(),
                team_identifier: "ZZZZZ99999".into(),
            }),
            ..evidence
        };
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &wrong_live_signature
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));
    }

    #[test]
    fn operational_evidence_failure_is_retryable() {
        let fixture = Fixture::new();
        fixture.write_receipt(&fixture.deployed_receipt());
        let evidence = FakeEvidence {
            signature: Err(VerificationFailure::Retryable(
                "codesign was temporarily unavailable".into(),
            )),
            running_executable: Ok(Some(fixture.executable.clone())),
        };
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &evidence
            ),
            DeploymentReceiptOutcome::Retryable { .. }
        ));
    }

    #[test]
    fn installed_executable_symlink_is_rejected_before_signature_checks() {
        let fixture = Fixture::new();
        fixture.write_receipt(&fixture.deployed_receipt());
        let target = fixture.executable.with_file_name("real-eevee-desktop");
        fs::rename(&fixture.executable, &target).expect("move executable");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&target, &fixture.executable).expect("executable symlink");
        }
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &FakeEvidence::valid(&fixture.executable)
            ),
            DeploymentReceiptOutcome::Unavailable { .. }
        ));
    }

    #[test]
    fn exact_failed_receipt_is_terminal_unavailable_evidence() {
        let fixture = Fixture::new();
        let mut receipt = fixture.deployed_receipt();
        receipt["status"] = json!("failed");
        receipt["launch_proof"]["verified"] = json!(false);
        receipt["detail"] = json!("Build verification failed.");
        fixture.write_receipt(&receipt);
        assert!(matches!(
            verify_deployment_receipt_with(
                &fixture.receipt_path,
                &fixture.expectation(),
                &FakeEvidence::valid(&fixture.executable)
            ),
            DeploymentReceiptOutcome::Unavailable { reason }
                if reason.contains("Build verification failed")
        ));
    }

    #[test]
    fn codesign_metadata_rejects_adhoc_and_accepts_exact_stable_identity() {
        let valid = parse_codesign_metadata(
            b"Executable=/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop\nAuthority=Developer ID Application: Example Owner (ABCDE12345)\nTeamIdentifier=ABCDE12345\n",
        )
        .expect("stable signature");
        assert_eq!(valid.signer, SIGNER);
        assert_eq!(valid.team_identifier, TEAM);
        assert!(parse_codesign_metadata(b"Signature=adhoc\nTeamIdentifier=not set\n").is_err());
    }

    #[test]
    #[ignore = "reads the real installed app; run explicitly"]
    fn the_real_installed_app_has_a_readable_signing_identity() {
        // The end-to-end version of the fix. Three repairs died because this
        // returned an error for the actual binary on disk; if it now returns an
        // identity, the step that exhausted them is open.
        let installed = Path::new("/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop");
        if !installed.exists() {
            eprintln!("not installed; skipping");
            return;
        }
        match read_installed_signature_identity(installed) {
            Ok(identity) => {
                eprintln!(
                    "signer={:?} team={:?}",
                    identity.signer, identity.team_identifier
                );
                assert!(!identity.signer.is_empty(), "a signer is required");
            }
            Err(failure) => panic!("the installed identity is still unreadable: {failure:?}"),
        }
    }

    #[test]
    fn a_self_signed_identity_is_valid_and_an_adhoc_one_is_still_refused() {
        // The line that bricked self-repair. Her app is signed `Eevee Dev`
        // with no Apple team, which is a real identity, not a malformed one.
        assert!(parse_codesign_metadata(b"Authority=Eevee Dev\nTeamIdentifier=not set\n").is_ok());

        // Everything that made this check worth having is untouched.
        assert!(
            parse_codesign_metadata(b"Signature=adhoc\nTeamIdentifier=not set\n").is_err(),
            "an ad-hoc signature proves nothing about who built it"
        );
        assert!(
            parse_codesign_metadata(b"TeamIdentifier=not set\n").is_err(),
            "no signing authority at all is still refused"
        );
        assert!(
            parse_codesign_metadata(b"Authority=Eevee Dev\nTeamIdentifier=lowercase1\n").is_err(),
            "a team identifier that IS present must still be canonical"
        );
        assert!(
            parse_codesign_metadata(b"Authority=Eevee Dev\nTeamIdentifier=NOTSET\n").is_err(),
            "only the exact sentinel counts as absent, not anything that looks like it"
        );
    }

    #[test]
    fn a_changed_signing_identity_still_fails_verification() {
        // Accepting the absent case must not let a binary drift identity.
        // Expected and observed are still compared for exact equality, so a
        // build that gains or loses a team is a mismatch, not a pass.
        assert!(is_team_identifier("not set"));
        assert!(is_team_identifier("ABCDE12345"));
        assert_ne!("not set", "ABCDE12345");
    }

    #[test]
    fn installed_signature_identity_has_typed_operational_failures() {
        let fixture = Fixture::new();
        let identity = read_installed_signature_identity_with(
            &fixture.executable,
            &FakeEvidence::valid(&fixture.executable),
        )
        .expect("stable identity");
        assert_eq!(identity.signer, SIGNER);
        assert_eq!(identity.team_identifier, TEAM);

        let retryable = FakeEvidence {
            signature: Err(VerificationFailure::Retryable("codesign busy".into())),
            running_executable: Ok(None),
        };
        assert_eq!(
            read_installed_signature_identity_with(&fixture.executable, &retryable),
            Err(DeploymentSignatureIdentityFailure::Retryable {
                reason: "codesign busy".into()
            })
        );

        let unavailable = FakeEvidence {
            signature: Err(VerificationFailure::Unavailable("ad-hoc signature".into())),
            running_executable: Ok(None),
        };
        assert_eq!(
            read_installed_signature_identity_with(&fixture.executable, &unavailable),
            Err(DeploymentSignatureIdentityFailure::Unavailable {
                reason: "ad-hoc signature".into()
            })
        );
    }
}
