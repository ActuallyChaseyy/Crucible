use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};

const MC_VERSION: &str = "1.21.1";
const SERVER_URL: &str =
    "https://piston-data.mojang.com/v1/objects/59353fb40c36d304f2035d51e7d6e6baa98dc05c/server.jar";
const SERVER_SHA1: &str = "59353fb40c36d304f2035d51e7d6e6baa98dc05c";
const SERVER_SHA256: &str = "e3bc55693e93cda0188f2e60aea28113fc647c5e85a15fa3d1b347349231b4bb";
const SERVER_SIZE: usize = 51_627_615;
const INNER_SERVER_SHA256: &str =
    "c301de10f575027d13eac18c7f34409d60648cf56a35d566aa1f530ff617840a";
const INNER_SERVER_SIZE: usize = 17_635_929;
const DATAPACK_MARKER: &str = ".pumpkin-source.json";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PUMPKIN_MINECRAFT_SERVER_JAR");
    println!(
        "cargo:rerun-if-changed={}",
        Path::new("../../assets/datapack")
            .join(DATAPACK_MARKER)
            .display()
    );

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .ok_or("Failed to resolve repository root directory")?;
    let assets_dir = repo_root.join("assets");
    let datapack_dir = assets_dir.join("datapack");
    let mc_data_dir = datapack_dir.join("data").join("minecraft");

    // Creating the datapack must not invalidate the build that generated it.
    println!(
        "cargo:rerun-if-changed={}",
        assets_dir.join("conventional_tags").display()
    );

    if mc_data_dir.is_dir() && datapack_is_current(&datapack_dir) {
        copy_conventional_tags(&assets_dir, &datapack_dir);
        return Ok(());
    }

    println!(
        "cargo:warning=Vanilla datapack missing at {}. Downloading Minecraft {MC_VERSION} server jar...",
        mc_data_dir.display()
    );

    if let Err(e) = ensure_datapack(&assets_dir, MC_VERSION) {
        return Err(format!(
            "Failed to download and extract vanilla datapack: {e}\n\
             Please ensure you have an active internet connection or set PUMPKIN_MINECRAFT_SERVER_JAR\n\
             or manually place Minecraft {MC_VERSION} data in {}",
            mc_data_dir.display()
        )
        .into());
    }

    Ok(())
}

fn copy_conventional_tags(assets_dir: &Path, datapack_dir: &Path) {
    let src = assets_dir.join("conventional_tags").join("data").join("c");
    let dst = datapack_dir.join("data").join("c");
    if src.is_dir() && !dst.is_dir() {
        let _ = copy_dir_all(&src, &dst);
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&from, &to)?;
        } else {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

fn datapack_is_current(datapack_dir: &Path) -> bool {
    fs::read_to_string(datapack_dir.join(DATAPACK_MARKER)).is_ok_and(|contents| {
        contents.contains(&format!(r#""minecraft_version":"{MC_VERSION}""#))
            && contents.contains(&format!(r#""server_sha256":"{SERVER_SHA256}""#))
    })
}

fn ensure_datapack(assets_dir: &Path, version: &str) -> Result<(), Box<dyn std::error::Error>> {
    let datapack_dir = assets_dir.join("datapack");

    let jar_bytes = if let Ok(path) = std::env::var("PUMPKIN_MINECRAFT_SERVER_JAR") {
        let path = PathBuf::from(path);
        if !path.is_file() {
            return Err(format!(
                "PUMPKIN_MINECRAFT_SERVER_JAR is not a file: {}",
                path.display()
            )
            .into());
        }
        println!(
            "cargo:warning=Using pinned local server jar from {}",
            path.display()
        );
        fs::read(path)?
    } else {
        cached_or_download_server_jar(version)?
    };

    verify_server_jar(&jar_bytes)?;
    println!("cargo:warning=Extracting datapack from server jar...");
    extract_datapack(&jar_bytes, version, &datapack_dir)?;
    copy_conventional_tags(assets_dir, &datapack_dir);
    println!("cargo:warning=Datapack extraction complete.");
    Ok(())
}

fn cached_or_download_server_jar(version: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let cache_dir = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".cache")))
        .ok_or("Cannot determine a cache directory for Minecraft 1.21.1")?
        .join("Crucible/vanilla")
        .join(version);
    fs::create_dir_all(&cache_dir)?;
    let cache_file = cache_dir.join(format!("{SERVER_SHA256}.jar"));
    if cache_file.is_file() {
        let bytes = fs::read(&cache_file)?;
        if verify_server_jar(&bytes).is_ok() {
            println!("cargo:warning=Using verified cached Minecraft {version} server jar");
            return Ok(bytes);
        }
        println!("cargo:warning=Discarding stale or invalid Minecraft {version} cache");
        fs::remove_file(&cache_file)?;
    }

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let client = reqwest::blocking::Client::builder()
        .user_agent("Pumpkin-Build/0.1.0")
        .build()?;

    println!(
        "cargo:warning=Downloading pinned Minecraft {version} server jar from {SERVER_URL}..."
    );
    let resp = client.get(SERVER_URL).send()?;
    if !resp.status().is_success() {
        return Err(format!("Server jar download failed with status {}", resp.status()).into());
    }

    let bytes = resp.bytes()?.to_vec();
    verify_server_jar(&bytes)?;
    let temporary = cache_dir.join(format!(".{SERVER_SHA256}.{}.tmp", std::process::id()));
    fs::write(&temporary, &bytes)?;
    fs::rename(temporary, cache_file)?;
    Ok(bytes)
}

fn verify_server_jar(bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    if bytes.len() != SERVER_SIZE
        || hex_digest::<Sha1>(bytes) != SERVER_SHA1
        || hex_digest::<Sha256>(bytes) != SERVER_SHA256
    {
        return Err(format!(
            "Minecraft {MC_VERSION} server jar failed pinned size/hash verification"
        )
        .into());
    }
    Ok(())
}

fn hex_digest<D: Digest + Default>(bytes: &[u8]) -> String {
    let mut digest = D::default();
    digest.update(bytes);
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn extract_datapack(
    server_jar_bytes: &[u8],
    version: &str,
    datapack_dir: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let inner_bytes = {
        let mut outer_zip = zip::ZipArchive::new(Cursor::new(server_jar_bytes))?;
        let inner_jar_name = format!("META-INF/versions/{version}/server-{version}.jar");
        let mut inner_file = outer_zip.by_name(&inner_jar_name)?;
        let mut inner_bytes = Vec::with_capacity(inner_file.size() as usize);
        inner_file.read_to_end(&mut inner_bytes)?;
        inner_bytes
    };

    if inner_bytes.len() != INNER_SERVER_SIZE
        || hex_digest::<Sha256>(&inner_bytes) != INNER_SERVER_SHA256
    {
        return Err(format!(
            "Minecraft {version} inner server jar failed pinned size/hash verification"
        )
        .into());
    }

    let mut inner_zip = zip::ZipArchive::new(Cursor::new(inner_bytes))?;
    let version_json: serde_json::Value = {
        let mut file = inner_zip.by_name("version.json")?;
        serde_json::from_reader(&mut file)?
    };
    if version_json["id"].as_str() != Some(MC_VERSION)
        || version_json["protocol_version"].as_i64() != Some(767)
        || version_json["world_version"].as_i64() != Some(3955)
        || version_json["pack_version"]["data"].as_i64() != Some(48)
    {
        return Err(format!(
            "Minecraft server jar does not contain the expected {MC_VERSION} version metadata"
        )
        .into());
    }

    let staging_dir = datapack_dir.with_extension(format!("staging-{}", std::process::id()));
    if staging_dir.exists() {
        fs::remove_dir_all(&staging_dir)?;
    }
    fs::create_dir_all(&staging_dir)?;

    for i in 0..inner_zip.len() {
        let mut file = inner_zip.by_index(i)?;
        let name = file.name()?;
        if !name.starts_with("data/") {
            continue;
        }
        let outpath = staging_dir.join(&*name);
        if file.is_dir() {
            fs::create_dir_all(&outpath)?;
        } else {
            if let Some(parent) = outpath.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut outfile = File::create(&outpath)?;
            io::copy(&mut file, &mut outfile)?;
        }
    }

    fs::write(
        staging_dir.join(DATAPACK_MARKER),
        format!(
            r#"{{"minecraft_version":"{MC_VERSION}","server_sha256":"{SERVER_SHA256}","inner_server_sha256":"{INNER_SERVER_SHA256}"}}\n"#
        ),
    )?;
    if datapack_dir.exists() {
        fs::remove_dir_all(datapack_dir)?;
    }
    fs::rename(staging_dir, datapack_dir)?;
    Ok(())
}
