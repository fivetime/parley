//! Stable Facade Framework metadata and HTTP evidence for older installers.

use std::{cmp::Ordering, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};

use super::RELEASES;

const VERSION_FILE: &str = "facade-framework-version.txt";
const CHECKSUMS: &str = "SHA256SUMS";

/// Selects the full ID of a newer stable build advertised by the release page.
pub fn latest_stable(current: &str) -> Result<Option<String>> {
    ensure!(
        crate::compare_builds(current, current).is_some(),
        "invalid local build {current}"
    );
    let marker = format!("{RELEASES}/latest/download/{VERSION_FILE}");
    let response = request(&marker, Request::Version)?;

    if response.http == Some(404) {
        let url = format!("{RELEASES}/latest");
        let response = request(&url, Request::LatestTag)?;
        if !response.exit.success() || response.http != Some(302) {
            bail!(
                "{url}: expected an HTTP 302 release redirect, {}",
                response.detail()
            );
        }
        let location = response
            .text
            .strip_prefix(&format!("{RELEASES}/tag/"))
            .unwrap_or_default();
        let strip = |product| {
            ["/", "%2F", "%2f"]
                .into_iter()
                .find_map(|slash| location.strip_prefix(&format!("{product}{slash}")))
                .filter(|tag| stable_version(tag).is_some())
        };
        let (tag, build) = if let Some(tag) = strip("framework") {
            (tag, format!("{tag}+framework.dev"))
        } else if let Some(tag) = strip("extension") {
            (tag, tag.to_owned())
        } else {
            bail!("{url}: did not redirect to a stable Facade release tag");
        };
        ensure!(
            crate::compare_builds(&build, current).is_some_and(|order| order != Ordering::Greater),
            "{url}: release {tag} is newer than this build, but {VERSION_FILE} returned HTTP 404"
        );
        return Ok(None);
    }

    let selected = response.version()?;
    Ok(crate::takes_over(&selected, current).then_some(selected))
}

/// Resolves the dated BUILD marker for one numeric release tag. None when the
/// marker is HTTP 404 under the release's tag and its historical tag: there is no such release.
pub fn release_build(version: &str) -> Result<Option<String>> {
    ensure!(
        stable_version(version).is_some(),
        "invalid release version {version}"
    );
    let tagged = |framework| -> Result<Option<String>> {
        let url = super::tagged_asset_url(version, VERSION_FILE, framework);
        let response = request(&url, Request::Version)?;
        if response.http == Some(404) {
            return Ok(None);
        }
        let build = response.version()?;
        ensure!(
            crate::build_version(&build) == version
                && crate::build_time(&build).is_some()
                && crate::is_framework_build(&build) == framework,
            "{url}: expected a dated BUILD for release {version}, found {build}"
        );
        Ok(Some(build))
    };
    match tagged(true) {
        Ok(Some(build)) => Ok(Some(build)),
        Ok(None) => tagged(false),
        Err(error) => match tagged(false) {
            Ok(None) => Err(error),
            legacy => legacy.with_context(|| format!("Framework release: {error:#}")),
        },
    }
}

pub(super) fn stable_version(version: &str) -> Option<[u64; 3]> {
    if !version.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    crate::version_of(version)
}

/// Which release asset failed and the HTTP status observed during acquisition.
pub struct UpgradeDownloadFailure {
    pub asset: String,
    pub http_status: Option<u16>,
}

/// Looks for corroborating HTTP failures after an older installer's generic package error.
pub fn legacy_package_failure(
    version: &str,
    installer_stderr: &str,
) -> Option<UpgradeDownloadFailure> {
    stable_version(version)?;
    let suffix = format!(" and its checksums for Facade {version} from GitHub or facadecode.com.");
    let archive = installer_stderr.lines().find_map(|line| {
        let line = line.strip_prefix("facade install: ").unwrap_or(line);
        let archive = line
            .strip_prefix("Could not download ")?
            .strip_suffix(&suffix)?;
        match archive {
            "facade-framework-linux-x64.tar.gz"
            | "facade-framework-linux-arm64.tar.gz"
            | "facade-framework-darwin-x64.tar.gz"
            | "facade-framework-darwin-arm64.tar.gz"
            | "facade-framework-win32-x64.zip"
            | "facade-framework-win32-arm64.zip" => Some(archive),
            _ => None,
        }
    })?;

    // Confirm the endpoint the older installer tried.
    missing_package_asset(
        &format!("{RELEASES}/download/extension%2F{version}"),
        archive,
    )
}

fn missing_package_asset(origin: &str, archive: &str) -> Option<UpgradeDownloadFailure> {
    for asset in [archive, CHECKSUMS] {
        let response = request(&format!("{origin}/{asset}"), Request::AssetStatus).ok()?;
        if matches!(response.http, Some(400..=599)) {
            return Some(UpgradeDownloadFailure {
                asset: asset.to_owned(),
                http_status: response.http,
            });
        }
        if !response.available() {
            return None;
        }
    }
    None
}

#[derive(Clone, Copy)]
enum Request {
    Version,
    LatestTag,
    AssetStatus,
}

struct Response {
    text: String,
    http: Option<u16>,
    exit: std::process::ExitStatus,
    stderr: String,
}

impl Response {
    fn available(&self) -> bool {
        self.exit.success() && matches!(self.http, Some(200..=299))
    }

    fn version(self) -> Result<String> {
        ensure!(self.available(), "{VERSION_FILE}: {}", self.detail());
        let version = self
            .text
            .strip_suffix("\r\n")
            .or_else(|| self.text.strip_suffix('\n'))
            .unwrap_or(&self.text);
        ensure!(
            crate::compare_builds(version, version) == Some(Ordering::Equal),
            "invalid stable build in {VERSION_FILE}"
        );
        Ok(version.to_owned())
    }

    fn detail(&self) -> String {
        if let Some(http) = self.http.filter(|http| self.exit.success() || *http >= 400) {
            return format!("received HTTP {http}");
        }
        if let Some(detail) = self
            .stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            return detail.to_owned();
        }
        format!("the request ended with {}", self.exit)
    }
}

fn request(url: &str, request: Request) -> Result<Response> {
    let program = curl_program()?;
    #[cfg(windows)]
    if !program.is_file() {
        return request_without_curl(url, request);
    }
    let mut command = super::super::programs::command(&program);
    command.args([
        "-q",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "-fsS",
        "--connect-timeout",
        "10",
        "--max-time",
        "30",
    ]);
    if !matches!(request, Request::LatestTag) {
        command.arg("--location");
    }
    if !matches!(request, Request::Version) {
        let discard = if cfg!(windows) { "NUL" } else { "/dev/null" };
        command.args(["--head", "--output", discard]);
    }
    // Keep the write-out separator independent of Windows newline translation.
    let write_out = if matches!(request, Request::LatestTag) {
        "%{redirect_url}\t%{http_code}"
    } else {
        "\t%{http_code}"
    };
    let output = command
        .args(["--write-out", write_out, url])
        .output()
        .with_context(|| format!("could not run {} for {url}", program.display()))?;
    Ok(response(&output))
}

/// [`request`] through PowerShell, where Windows has no curl.exe. It writes what curl would.
#[cfg(windows)]
fn request_without_curl(url: &str, request: Request) -> Result<Response> {
    let (method, redirects, text) = match request {
        Request::Version => ("GET", 10, "$response.Text"),
        Request::LatestTag => ("HEAD", 0, "$response.Location"),
        Request::AssetStatus => ("HEAD", 10, "''"),
    };
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
{}
$response = Invoke-HttpsRequest -Url $env:FACADE_REQUEST_URL -Method {method} -Redirects {redirects}
[Console]::Out.Write({text} + "`t" + $response.Status)
if ($response.Problem) {{ [Console]::Error.WriteLine($response.Problem); exit 1 }}
if ([int] $response.Status -ge 400) {{ exit 22 }}
"#,
        super::HTTPS_REQUEST
    );
    let output = super::super::programs::command("powershell.exe")
        .env("FACADE_REQUEST_URL", url)
        .args(super::POWERSHELL_OPTIONS)
        .args(["-Command", &script])
        .output()
        .with_context(|| format!("could not run powershell.exe for {url}"))?;
    Ok(response(&output))
}

fn response(output: &std::process::Output) -> Response {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (body, status) = stdout.rsplit_once('\t').unwrap_or((&stdout, ""));
    let http = match status.as_bytes() {
        [b'1'..=b'5', b'0'..=b'9', b'0'..=b'9'] => status.parse().ok(),
        _ => None,
    };
    Response {
        text: body.to_owned(),
        http,
        exit: output.status,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

pub(super) fn test_curl_program() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    return std::env::var_os("FACADE_TEST_RELEASE_CURL")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    #[cfg(not(debug_assertions))]
    None
}

fn curl_program() -> Result<PathBuf> {
    if let Some(program) = test_curl_program() {
        return Ok(program);
    }
    #[cfg(unix)]
    return Ok(PathBuf::from("curl"));
    #[cfg(windows)]
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .context("could not locate system curl: SystemRoot must be an absolute path")
        .map(|root| root.join(r"System32\curl.exe"))
}
