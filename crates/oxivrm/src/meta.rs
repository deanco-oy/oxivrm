//! Who made the avatar, and what its license allows.

use serde_json::Value;

use crate::{
    gltf::Gltf,
    json::{array, index, text},
};

/// Who may perform as the avatar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum AvatarPermission {
    #[default]
    OnlyAuthor,
    OnlySeparatelyLicensedPerson,
    Everyone,
}

/// Which commercial use is allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(missing_docs)]
pub enum CommercialUse {
    #[default]
    PersonalNonProfit,
    PersonalProfit,
    Corporation,
}

/// Title, authors and permissions.
///
/// Anything the file leaves open is reported as not allowed. VRM 0.x
/// permissions are mapped to the closest 1.0 ones, never to wider ones. Before
/// relying on them, read [`Meta::source`] and the license it links to.
#[derive(Debug, Clone, Default)]
#[allow(missing_docs)]
pub struct Meta {
    pub name: String,
    pub version: Option<String>,
    pub authors: Vec<String>,
    pub contact: Option<String>,
    pub references: Vec<String>,
    pub license_urls: Vec<String>,
    /// Index of the glTF image with the avatar's portrait.
    pub thumbnail: Option<usize>,
    pub avatar_permission: AvatarPermission,
    pub commercial_use: CommercialUse,
    pub allow_violent_use: bool,
    pub allow_sexual_use: bool,
    pub allow_political_or_religious_use: bool,
    pub allow_antisocial_or_hate_use: bool,
    pub allow_redistribution: bool,
    /// Whether the author must be credited.
    pub credit_required: bool,
    /// The metadata exactly as the file has it.
    pub source: Value,
}

impl Meta {
    pub(crate) fn vrm1(m: &Value, gltf: &Gltf) -> Self {
        let allowed = |key: &str| m[key].as_bool().unwrap_or(false);
        let texts = |key: &str| array(&m[key]).iter().filter_map(text).collect::<Vec<_>>();
        Self {
            name: text(&m["name"]).unwrap_or_default(),
            version: text(&m["version"]),
            authors: texts("authors"),
            contact: text(&m["contactInformation"]),
            references: texts("references"),
            license_urls: [&m["licenseUrl"], &m["otherLicenseUrl"]].into_iter().filter_map(text).collect(),
            thumbnail: index(&m["thumbnailImage"], gltf.json.images.len()),
            avatar_permission: match m["avatarPermission"].as_str() {
                Some("everyone") => AvatarPermission::Everyone,
                Some("onlySeparatelyLicensedPerson") => AvatarPermission::OnlySeparatelyLicensedPerson,
                _ => AvatarPermission::OnlyAuthor,
            },
            commercial_use: match m["commercialUsage"].as_str() {
                Some("corporation") => CommercialUse::Corporation,
                Some("personalProfit") => CommercialUse::PersonalProfit,
                _ => CommercialUse::PersonalNonProfit,
            },
            allow_violent_use: allowed("allowExcessivelyViolentUsage"),
            allow_sexual_use: allowed("allowExcessivelySexualUsage"),
            allow_political_or_religious_use: allowed("allowPoliticalOrReligiousUsage"),
            allow_antisocial_or_hate_use: allowed("allowAntisocialOrHateUsage"),
            allow_redistribution: allowed("allowRedistribution"),
            credit_required: m["creditNotation"] != "unnecessary",
            source: m.clone(),
        }
    }

    pub(crate) fn vrm0(m: &Value, gltf: &Gltf) -> Self {
        // The misspelled "Ussage" is what the VRM 0.x format uses.
        let allowed = |key: &str| m[key] == "Allow";
        let list = |keys: &[&str]| keys.iter().filter_map(|k| text(&m[*k])).collect::<Vec<_>>();
        let texture = index(&m["texture"], gltf.json.textures.len());
        Self {
            name: text(&m["title"]).unwrap_or_default(),
            version: text(&m["version"]),
            authors: list(&["author"]),
            contact: text(&m["contactInformation"]),
            references: list(&["reference"]),
            license_urls: list(&["otherLicenseUrl", "otherPermissionUrl"]),
            thumbnail: texture.and_then(|t| gltf.json.textures[t].source),
            avatar_permission: match m["allowedUserName"].as_str() {
                Some("Everyone") => AvatarPermission::Everyone,
                Some("ExplicitlyLicensedPerson") => AvatarPermission::OnlySeparatelyLicensedPerson,
                _ => AvatarPermission::OnlyAuthor,
            },
            commercial_use: match allowed("commercialUssageName") {
                true => CommercialUse::PersonalProfit,
                false => CommercialUse::PersonalNonProfit,
            },
            allow_violent_use: allowed("violentUssageName"),
            allow_sexual_use: allowed("sexualUssageName"),
            credit_required: true,
            source: m.clone(),
            ..Self::default()
        }
    }
}
