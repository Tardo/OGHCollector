// Copyright Alexandre D. Díaz
/// An OSV advisory PyPI reports for a release.
#[derive(Debug)]
pub struct Vulnerability {
    pub id: String,
    pub details: String,
    /// The fixed releases, `, `-joined.
    pub fixed_in: String,
}

#[derive(Debug)]
pub struct PypiClient {
    client: reqwest::Client,
    base: String,
}

impl PypiClient {
    pub fn new() -> Self {
        Self::with_base("https://pypi.python.org/pypi")
    }

    pub fn with_base(base: &str) -> Self {
        Self {
            client: crate::gitclient::http_client(),
            base: base.to_string(),
        }
    }

    async fn request(
        &self,
        package: &str,
        version: Option<&str>,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let full_url = if let Some(ver) = version {
            format!("{}/{package}/{ver}/json", self.base)
        } else {
            format!("{}/{package}/json", self.base)
        };
        let res = self
            .client
            .get(full_url)
            .header(reqwest::header::USER_AGENT, "OGHCollector")
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await?;
        Ok(res)
    }

    async fn request_json(
        &self,
        package: &str,
        version: Option<&str>,
    ) -> Result<serde_json::Value, reqwest::Error> {
        let req = self.request(package, version).await?;
        req.json().await
    }

    pub async fn get_package_info(
        &self,
        package: &str,
        version: Option<&str>,
    ) -> Result<serde_json::Value, reqwest::Error> {
        let res = self.request_json(package, version).await?;
        Ok(res)
    }

    /// The advisories of `package` `version` (PyPI's `vulnerabilities`); `None` = the answer has
    /// no such list (an unknown release, an error), which isn't "no advisories".
    pub async fn vulnerabilities(
        &self,
        package: &str,
        version: &str,
    ) -> Result<Option<Vec<Vulnerability>>, reqwest::Error> {
        let info = self.get_package_info(package, Some(version)).await?;
        let Some(vulns) = info["vulnerabilities"].as_array() else {
            return Ok(None);
        };
        let vulns = vulns
            .iter()
            .filter_map(|vuln| {
                Some(Vulnerability {
                    id: vuln["id"].as_str()?.to_string(),
                    details: vuln["details"].as_str().unwrap_or("").to_string(),
                    fixed_in: vuln["fixed_in"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(serde_json::Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                })
            })
            .collect();
        Ok(Some(vulns))
    }

    pub async fn get_nearest_version(
        &self,
        package: &str,
        version: &str,
    ) -> Result<Option<String>, reqwest::Error> {
        let values = self.get_package_info(package, None).await?;
        let ver_orig_parts = version
            .split(".")
            .collect::<Vec<&str>>()
            .iter()
            .map(|&x| x.parse::<i16>().unwrap_or(-1))
            .collect::<Vec<i16>>();
        let Some(releases) = values["releases"].as_object() else {
            return Ok(None);
        };
        let mut res: Option<String> = None;
        for (rel_ver, _) in releases {
            let ver_str = rel_ver;
            let ver_parts = ver_str
                .split(".")
                .collect::<Vec<&str>>()
                .iter()
                .map(|&x| x.parse::<i16>().unwrap_or(-1))
                .collect::<Vec<i16>>();

            for (index, ver_part) in ver_parts.iter().enumerate() {
                if index >= ver_orig_parts.len() || ver_part > &ver_orig_parts[index] {
                    break;
                }
                if *ver_part == -1 || ver_orig_parts[index] == -1 {
                    continue;
                }

                log::info!("Check if '{}' < '{}'...", ver_part, ver_orig_parts[index]);
                if ver_part < &ver_orig_parts[index] {
                    res = Some(ver_str.to_string());
                }
            }
        }
        Ok(res)
    }
}
