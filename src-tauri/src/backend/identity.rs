use super::fingerprint_valid;
use anyhow::{Context, Result, ensure};
use localsend::crypto::cert::{
    SelfSignedCert, fingerprint_from_cert_der, generate_self_signed, public_key_from_cert_der,
    verify_cert_from_der,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, DirBuilder},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

#[derive(Deserialize, Serialize)]
struct StoredIdentity {
    certificate_pem: String,
    private_key_pem: String,
}

pub(super) fn load_or_create(directory: &Path) -> Result<SelfSignedCert> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory.join("trusted-peers"))?;
    let path = directory.join("identity.json");
    match fs::read(&path) {
        Ok(bytes) => return decode_identity(&bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let identity = generate_self_signed()?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(
        temporary.as_file_mut(),
        &StoredIdentity {
            certificate_pem: identity.certificate_pem.clone(),
            private_key_pem: identity.private_key_pem.clone(),
        },
    )?;
    temporary.flush()?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(&path) {
        Ok(_) => Ok(identity),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
            decode_identity(&fs::read(path)?)
        }
        Err(error) => Err(error.error.into()),
    }
}

fn decode_identity(bytes: &[u8]) -> Result<SelfSignedCert> {
    let stored: StoredIdentity =
        serde_json::from_slice(bytes).context("Invalid stored identity")?;
    let certificate = pem::parse(&stored.certificate_pem)?;
    ensure!(
        certificate.tag() == "CERTIFICATE",
        "Invalid stored certificate"
    );
    let der = certificate.contents();
    verify_cert_from_der(der, None)?;
    Ok(SelfSignedCert {
        certificate_pem: stored.certificate_pem,
        private_key_pem: stored.private_key_pem,
        public_key_pem: public_key_from_cert_der(der)?,
        fingerprint: fingerprint_from_cert_der(der),
    })
}

fn trust_path(directory: &Path, fingerprint: &str) -> Result<PathBuf> {
    ensure!(fingerprint_valid(fingerprint), "Invalid fingerprint");
    Ok(directory
        .join("trusted-peers")
        .join(fingerprint.to_ascii_uppercase()))
}

pub(super) async fn is_trusted(directory: &Path, fingerprint: &str, alias: &str) -> Result<bool> {
    let path = trust_path(directory, fingerprint)?;
    match tokio::fs::symlink_metadata(&path).await {
        Ok(metadata) if metadata.is_file() => Ok(tokio::fs::read_to_string(path).await? == alias),
        Ok(_) => Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(super) async fn remember_trusted(
    directory: &Path,
    fingerprint: &str,
    alias: &str,
) -> Result<()> {
    let path = trust_path(directory, fingerprint)?;
    let trust_directory = directory.join("trusted-peers");
    let alias = alias.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut temporary = tempfile::NamedTempFile::new_in(trust_directory)?;
        temporary.write_all(alias.as_bytes())?;
        temporary.as_file().sync_all()?;
        temporary.persist(path).map_err(|error| error.error)?;
        Ok(())
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn identity_and_recipient_trust_survive_reload() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path();
        let first = load_or_create(path)?;
        let next = load_or_create(path)?;
        assert_eq!(first.fingerprint, next.fingerprint);
        assert!(first.private_key_pem == next.private_key_pem);

        let other_fingerprint = "ab".repeat(32);
        assert!(!is_trusted(path, &first.fingerprint, "Meadow").await?);
        remember_trusted(path, &first.fingerprint, "Meadow").await?;
        assert!(is_trusted(path, &first.fingerprint.to_ascii_lowercase(), "Meadow").await?);
        assert!(!is_trusted(path, &first.fingerprint, "Other name").await?);
        assert!(!is_trusted(path, &other_fingerprint, "Meadow").await?);

        remember_trusted(path, &first.fingerprint, "Meadow Desktop").await?;
        assert!(is_trusted(path, &first.fingerprint, "Meadow Desktop").await?);
        assert!(!is_trusted(path, &first.fingerprint, "Meadow").await?);
        Ok(())
    }
}
