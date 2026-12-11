use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::io::Write;
use std::path::Path;

const MODRINTH_API: &str = "https://api.modrinth.com/v2";

#[derive(Debug, Deserialize, Clone)]
pub struct SearchResponse {
    pub hits: Vec<ProjectHit>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ProjectHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub downloads: u64,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Version {
    pub id: String,
    pub project_id: String,
    pub version_number: String,
    pub files: Vec<VersionFile>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct VersionFile {
    pub url: String,
    pub filename: String,
    pub primary: bool,
}

pub fn search(query: &str, game_version: &str, limit: u32) -> Result<Vec<ProjectHit>> {
    let facets = format!("[[\"versions:{}\"],[\"project_type:mod\"]]", game_version);
    let limit = limit.to_string();
    let client = reqwest::blocking::Client::new();
    let resp = client
        .get(format!("{MODRINTH_API}/search"))
        .query(&[
            ("query", query),
            ("facets", facets.as_str()),
            ("limit", limit.as_str()),
        ])
        .send()
        .context("modrinth search request failed")?
        .error_for_status()
        .context("modrinth search returned error")?;
    let body: SearchResponse = resp.json().context("failed to parse modrinth search")?;
    Ok(body.hits)
}

pub fn project_versions(project_id: &str, game_version: &str) -> Result<Vec<Version>> {
    let loaders = "[\"fabric\",\"quilt\",\"neoforge\",\"forge\"]";
    let game_versions = format!("[\"{}\"]", game_version);
    let client = reqwest::blocking::Client::new();
    let resp = client
        .get(format!("{MODRINTH_API}/project/{project_id}/version"))
        .query(&[("loaders", loaders), ("game_versions", game_versions.as_str())])
        .send()
        .context("modrinth versions request failed")?
        .error_for_status()
        .context("modrinth versions returned error")?;
    let versions: Vec<Version> = resp.json().context("failed to parse modrinth versions")?;
    Ok(versions)
}

pub fn install_mod(project_id: &str, game_version: &str, mods_dir: &Path) -> Result<String> {
    let versions = project_versions(project_id, game_version)?;
    let version = versions
        .into_iter()
        .next()
        .context("no compatible mod version found")?;
    let file = version
        .files
        .iter()
        .find(|f| f.primary)
        .or_else(|| version.files.first())
        .context("mod version has no files")?;

    fs::create_dir_all(mods_dir).context("failed to create mods dir")?;
    let dest = mods_dir.join(&file.filename);
    let bytes = reqwest::blocking::get(&file.url)
        .context("failed to download mod")?
        .error_for_status()
        .context("mod download returned error")?
        .bytes()
        .context("failed to read mod bytes")?;
    let mut f = fs::File::create(&dest).context("failed to create mod file")?;
    f.write_all(&bytes).context("failed to write mod file")?;
    Ok(file.filename.clone())
}
