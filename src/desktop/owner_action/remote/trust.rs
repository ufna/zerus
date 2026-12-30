//! Separate keys, policy and reservations from the Windows installer.
use super::*;
use rand_core::{OsRng, RngCore};
use std::io::Read;

const STORE: &str = "owner-actions-v1";
const SEED: &str = "signing-key";

pub(super) fn directory(config: &Config, create: bool) -> Result<Directory> {
    let root = Directory::open(&config.dir).map_err(anyhow::Error::msg)?;
    let dir = match root.child(STORE) {
        Ok(dir) => dir,
        Err(_) if create => root
            .create(STORE, &format!(".owner-{}", uuid::Uuid::new_v4()))
            .map_err(anyhow::Error::msg)?,
        Err(_) => bail!("Owner action controller is not provisioned"),
    };
    ensure!(
        dir.private().map_err(anyhow::Error::msg)?,
        "Unsafe owner action directory"
    );
    Ok(dir)
}

fn read(dir: &Directory, name: &str, cap: usize) -> Result<Vec<u8>> {
    ensure!(
        dir.private().map_err(anyhow::Error::msg)?,
        "Unsafe owner action directory"
    );
    let mut bytes = Vec::new();
    dir.read_private(name)
        .map_err(anyhow::Error::msg)?
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= cap, "Oversized owner action file");
    dir.verify().map_err(anyhow::Error::msg)?;
    Ok(bytes)
}

pub(super) fn signer(dir: &Directory, create: bool) -> Result<SigningKey> {
    if create
        && dir
            .read_private_optional(SEED)
            .map_err(anyhow::Error::msg)?
            .is_none()
    {
        let mut bytes = [0; 32];
        OsRng
            .try_fill_bytes(&mut bytes)
            .context("Owner controller random source unavailable")?;
        dir.write_new(SEED, &bytes).map_err(anyhow::Error::msg)?;
    }
    let seed: [u8; 32] = read(dir, SEED, 32)?
        .try_into()
        .map_err(|_| anyhow!("Invalid owner controller signing identity"))?;
    Ok(SigningKey::from_bytes(&seed))
}

pub(super) fn decode<const N: usize>(text: &str) -> Result<[u8; N]> {
    ensure!(
        text.len() == N * 2 && !text.bytes().any(|b| b.is_ascii_uppercase()),
        "Invalid owner controller encoding"
    );
    let mut out = [0; N];
    hex::decode_to_slice(text, &mut out)?;
    Ok(out)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub(super) source: String,
    target: String,
    public_key: String,
    operations: Vec<String>,
}

impl Policy {
    pub(super) fn verifier(&self) -> Result<VerifyingKey> {
        let key = VerifyingKey::from_bytes(&decode(&self.public_key)?)?;
        ensure!(
            !key.is_weak() && VerifyingKey::from(key.to_edwards()).to_bytes() == key.to_bytes(),
            "Invalid owner controller key"
        );
        Ok(key)
    }

    pub(super) fn fingerprint(&self) -> Result<String> {
        digest(&(&self.source, &self.target, &self.public_key))
    }
}

pub(super) fn fingerprint(source: &str, target: &str, key: &SigningKey) -> Result<String> {
    digest(&(source, target, hex::encode(key.verifying_key().as_bytes())))
}

pub(super) fn controller(config: &Config, target: &str) -> Result<Value> {
    let source = crate::state::session_graph::caller_machine(config).map_err(anyhow::Error::msg)?;
    ensure!(
        uuid(&source) && uuid(target) && source != target,
        "Invalid owner controller or destination"
    );
    let key = signer(&directory(config, true)?, true)?;
    Ok(serde_json::to_value(Policy {
        source,
        target: target.into(),
        public_key: hex::encode(key.verifying_key().as_bytes()),
        // Only the external deployment chooses the destination's grants.
        operations: Vec::new(),
    })?)
}

pub(super) fn policy(dir: &Directory, target: &str, operation: &str) -> Result<Policy> {
    let pin: Policy = serde_json::from_slice(&read(dir, "controller.json", 2048)?)?;
    ensure!(
        uuid(&pin.source) && pin.target == target && uuid(target) && pin.source != target,
        "Owner controller identity mismatch"
    );
    ensure!(
        pin.operations.len() <= OPERATIONS.len()
            && pin
                .operations
                .iter()
                .enumerate()
                .all(|(i, op)| OPERATIONS.contains(&op.as_str())
                    && !pin.operations[..i].contains(op))
            && pin.operations.iter().any(|op| op == operation),
        "Owner action not delegated by this profile"
    );
    pin.verifier()?;
    Ok(pin)
}
