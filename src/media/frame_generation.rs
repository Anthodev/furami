//! Session-scoped RIFE 4.6 frame generation. A plan freezes the verified
//! install, exact Vulkan adapter and admitted input rate. Only monotonic
//! filter evidence can show that synthesis is running.
use crate::domain::capture::{CaptureMode, CapturedFourCc, FrameRate, FrameSize};
use crate::media::{qualification::QualificationVideo, rife_install::VerifiedRifeInstall};
use ash::vk;
use serde::{Deserialize, Serialize};

/// Label of the single allowlisted mpv video filter for this feature.
pub const FILTER_LABEL: &str = "furami-framegen";
/// Key the filter writes on its outputs (`vf-metadata/<label>/by-key/<key>`).
pub const METADATA_KEY: &str = "furami.framegen";

/// The four exact capture rationals the private filter was qualified for.
const ADMITTED_RATES: [(u32, u32); 4] = [(30, 1), (30000, 1001), (60, 1), (60000, 1001)];
/// Five slots at a worst-case two bytes/pixel must fit in 256 MiB.
const MAX_PIXELS: u64 = 256 * 1024 * 1024 / (5 * 2);

/// RIFE playback multiplier, selected only for the current capture session.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum FrameGenerationMode {
    #[default]
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "2x")]
    Twice,
}

impl FrameGenerationMode {
    pub const ALL: [Self; 2] = [Self::Off, Self::Twice];

    pub const fn token(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Twice => "2x",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Twice => "2× — Experimental",
        }
    }

    pub fn from_token(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.token().eq_ignore_ascii_case(value))
    }

    const fn multiplier(self) -> Option<u8> {
        match self {
            Self::Off => None,
            Self::Twice => Some(2),
        }
    }
}

// ---------------------------------------------------------------------------
// Unavailability reasons and reported status
// ---------------------------------------------------------------------------

/// Why frame generation is not in service. Every reason is terminal for the
/// current attempt; the owner restores the same capture with `Off`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameGenerationUnavailable {
    /// No usable Vulkan loader (dynamic `Entry::load` failed).
    MissingLoader,
    /// The loader exists but instance creation or enumeration failed.
    ProbeFailed,
    /// No eligible physical Vulkan adapter.
    MissingGpu,
    /// More than one eligible adapter, with no explicit device choice.
    AmbiguousGpu,
    /// An explicitly selected adapter is no longer in the inventory.
    SelectedGpuMissing,
    /// The probe snapshot no longer matches the live capture/source.
    StaleProbe,
    /// The resolved capture tuple is outside the admitted formats and rates.
    IncompatibleCapture,
    /// The optional helper and weights have not been installed.
    MissingInstall,
    /// The local installation could not be verified.
    InvalidInstall,
    /// Structurally invalid use; never a substitution for another mode.
    Unsupported,
    /// Synthesis missed the output budget and must not be published.
    Overload,
    /// The private filter reported a terminal failure for this instance.
    Failed,
    /// No valid filter metadata arrived inside the attestation budget.
    Unattested,
    /// Native video proof was lost; priority stays with the capture pipeline.
    NativeProofLost,
}

impl FrameGenerationUnavailable {
    /// Stable report token, identical to the serde representation.
    pub const fn token(self) -> &'static str {
        match self {
            Self::MissingLoader => "missing_loader",
            Self::ProbeFailed => "probe_failed",
            Self::MissingGpu => "missing_gpu",
            Self::AmbiguousGpu => "ambiguous_gpu",
            Self::SelectedGpuMissing => "selected_gpu_missing",
            Self::StaleProbe => "stale_probe",
            Self::IncompatibleCapture => "incompatible_capture",
            Self::MissingInstall => "missing_install",
            Self::InvalidInstall => "invalid_install",
            Self::Unsupported => "unsupported",
            Self::Overload => "overload",
            Self::Failed => "failed",
            Self::Unattested => "unattested",
            Self::NativeProofLost => "native_proof_lost",
        }
    }

    /// Stable human sentence for the settings row and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MissingLoader => "Vulkan loader is not available",
            Self::ProbeFailed => "GPU probe failed",
            Self::MissingGpu => "No physical Vulkan GPU found",
            Self::AmbiguousGpu => "More than one Vulkan adapter found",
            Self::SelectedGpuMissing => "The selected Vulkan GPU is no longer available",
            Self::StaleProbe => "RIFE availability check is out of date",
            Self::IncompatibleCapture => "Capture mode is not compatible",
            Self::MissingInstall => "Install RIFE 4.6 to use frame generation",
            Self::InvalidInstall => "The RIFE 4.6 installation could not be verified",
            Self::Unsupported => "Frame generation is unavailable",
            Self::Overload => "Frame generation could not keep up",
            Self::Failed => "Frame generation failed",
            Self::Unattested => "Frame generation proof is missing",
            Self::NativeProofLost => "Native proof lost",
        }
    }
}

impl std::fmt::Display for FrameGenerationUnavailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.label())
    }
}

impl std::error::Error for FrameGenerationUnavailable {}

/// What the owner actually observes, separate from the requested mode.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", content = "reason", rename_all = "snake_case")]
pub enum FrameGenerationStatus {
    #[default]
    Off,
    Starting,
    /// Entry rate is 60 with repeats not yet proven.
    WaitingForRepeatedFrames,
    /// Entry rate is 30 and no stable motion is available yet.
    WaitingForMotion,
    Generating,
    Unavailable(FrameGenerationUnavailable),
}

impl FrameGenerationStatus {
    /// Stable report token for the state itself.
    pub const fn token(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Starting => "starting",
            Self::WaitingForRepeatedFrames => "waiting_for_repeated_frames",
            Self::WaitingForMotion => "waiting_for_motion",
            Self::Generating => "generating",
            Self::Unavailable(_) => "unavailable",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Starting => "Starting",
            Self::WaitingForRepeatedFrames => "Waiting for repeated frames",
            Self::WaitingForMotion => "Waiting for motion",
            Self::Generating => "Generating",
            Self::Unavailable(_) => "Unavailable",
        }
    }

    pub const fn reason(self) -> Option<FrameGenerationUnavailable> {
        match self {
            Self::Unavailable(reason) => Some(reason),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Checked plan
// ---------------------------------------------------------------------------

/// Inference quality for synthesized frames, independent of capture and output size.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InferenceProfile {
    #[default]
    Normal,
    Performance,
    NormalUpscaled,
    PerformanceUpscaled,
}

impl InferenceProfile {
    pub(crate) const fn from_options(performance: bool, upscaling: bool) -> Self {
        match (performance, upscaling) {
            (false, false) => Self::Normal,
            (true, false) => Self::Performance,
            (false, true) => Self::NormalUpscaled,
            (true, true) => Self::PerformanceUpscaled,
        }
    }

    pub(crate) const fn performance(self) -> bool {
        matches!(self, Self::Performance | Self::PerformanceUpscaled)
    }

    pub(crate) const fn upscaling(self) -> bool {
        matches!(self, Self::NormalUpscaled | Self::PerformanceUpscaled)
    }
}

/// One verified RIFE 4.6 installation, exact adapter and admitted input rate.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct FrameGenerationPlan {
    mode: FrameGenerationMode,
    device_uuid: [u8; 16],
    input_rate: FrameRate,
    #[serde(skip_serializing_if = "Option::is_none")]
    inference_profile: Option<InferenceProfile>,
    #[serde(skip)]
    install: VerifiedRifeInstall,
}

impl FrameGenerationPlan {
    pub(crate) fn new(
        mode: FrameGenerationMode,
        device_uuid: [u8; 16],
        input_rate: FrameRate,
        install: VerifiedRifeInstall,
    ) -> Result<Self, FrameGenerationUnavailable> {
        if mode != FrameGenerationMode::Twice
            || device_uuid == [0; 16]
            || !rate_admitted(input_rate)
        {
            return Err(FrameGenerationUnavailable::Unsupported);
        }
        Ok(Self {
            mode,
            device_uuid,
            input_rate,
            inference_profile: None,
            install,
        })
    }

    pub const fn mode(&self) -> FrameGenerationMode {
        self.mode
    }

    pub const fn device_uuid(&self) -> [u8; 16] {
        self.device_uuid
    }

    pub fn uuid_string(&self) -> String {
        uuid_string(self.device_uuid)
    }

    pub const fn input_rate(&self) -> FrameRate {
        self.input_rate
    }

    pub(crate) fn with_inference_profile(mut self, profile: InferenceProfile) -> Self {
        self.inference_profile = Some(profile);
        self
    }

    pub const fn inference_profile(&self) -> Option<InferenceProfile> {
        self.inference_profile
    }

    /// lavfi borrows these descriptors from the plan for the owner's lifetime.
    pub fn filter_spec(&self) -> String {
        let [helper_fd, param_fd, model_fd] = self.install.raw_fds();
        let multiplier = self.mode.multiplier().expect("checked active mode");
        // Omission keeps the qualification harness's environment override.
        let profile = match self.inference_profile {
            None => "",
            Some(InferenceProfile::Normal) => ":inference_profile=1",
            Some(InferenceProfile::Performance) => ":inference_profile=2",
            Some(InferenceProfile::NormalUpscaled) => ":inference_profile=3",
            Some(InferenceProfile::PerformanceUpscaled) => ":inference_profile=4",
        };
        format!(
            "@{FILTER_LABEL}:lavfi=[furami_framegen=multiplier={multiplier}{profile}:device={}:rate_num={}:rate_den={}:helper_fd={helper_fd}:param_fd={param_fd}:model_fd={model_fd}]",
            self.uuid_string(),
            self.input_rate.numerator(),
            self.input_rate.denominator(),
        )
    }
}

fn push_hex(output: &mut String, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &byte in bytes {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 0x0f)] as char);
    }
}

/// Canonical lowercase hyphenated UUID.
pub(crate) fn uuid_string(uuid: [u8; 16]) -> String {
    let mut text = String::with_capacity(36);
    push_hex(&mut text, &uuid[..4]);
    for part in [&uuid[4..6], &uuid[6..8], &uuid[8..10], &uuid[10..]] {
        text.push('-');
        push_hex(&mut text, part);
    }
    text
}

// ---------------------------------------------------------------------------
// GPU inventory
// ---------------------------------------------------------------------------

/// One integrated or discrete Vulkan adapter with a non-nil UUID. The probe
/// does not attest that RIFE works on it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GpuCandidate {
    uuid: [u8; 16],
    name: String,
}

impl GpuCandidate {
    pub(crate) const fn uuid(&self) -> [u8; 16] {
        self.uuid
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Result of one probe pass; owned values, no live Vulkan handles. An empty
/// inventory is a proven absence of eligible adapters, not an unprobed state.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GpuInventory {
    candidates: Vec<GpuCandidate>,
}

impl GpuInventory {
    /// Adapters offered in the selector: entries whose UUID is shared with
    /// another enumerated adapter cannot be addressed uniquely and are omitted.
    pub(crate) fn candidates(&self) -> Vec<&GpuCandidate> {
        self.candidates
            .iter()
            .filter(|candidate| self.uuid_count(candidate.uuid) == 1)
            .collect()
    }

    pub(crate) fn resolve(
        &self,
        explicit_uuid: Option<[u8; 16]>,
    ) -> Result<&GpuCandidate, FrameGenerationUnavailable> {
        match explicit_uuid {
            Some(uuid) => {
                let mut matches = self
                    .candidates
                    .iter()
                    .filter(|candidate| candidate.uuid == uuid);
                let first = matches
                    .next()
                    .ok_or(FrameGenerationUnavailable::SelectedGpuMissing)?;
                if matches.next().is_some() {
                    return Err(FrameGenerationUnavailable::AmbiguousGpu);
                }
                Ok(first)
            }
            None => self.unique_device(),
        }
    }

    fn uuid_count(&self, uuid: [u8; 16]) -> usize {
        self.candidates
            .iter()
            .filter(|candidate| candidate.uuid == uuid)
            .count()
    }

    fn unique_device(&self) -> Result<&GpuCandidate, FrameGenerationUnavailable> {
        match self.candidates.as_slice() {
            [candidate] => Ok(candidate),
            [] => Err(FrameGenerationUnavailable::MissingGpu),
            _ => Err(FrameGenerationUnavailable::AmbiguousGpu),
        }
    }
}

// ---------------------------------------------------------------------------
// Admission
// ---------------------------------------------------------------------------

fn rate_admitted(rate: FrameRate) -> bool {
    ADMITTED_RATES.iter().any(|&(numerator, denominator)| {
        rate.numerator() == numerator && rate.denominator() == denominator
    })
}

fn size_admitted(size: FrameSize) -> bool {
    // FrameSize already guarantees both dimensions are positive.
    size.width().is_multiple_of(2)
        && size.height().is_multiple_of(2)
        && u64::from(size.width()) * u64::from(size.height()) <= MAX_PIXELS
}

fn fourcc_admitted(fourcc: CapturedFourCc) -> bool {
    matches!(
        fourcc.bytes(),
        [b'N', b'V', b'1', b'2'] | [b'Y', b'U', b'Y', b'V'] | [b'M', b'J', b'P', b'G']
    )
}

pub(crate) fn capture_admitted(capture: CaptureMode) -> bool {
    fourcc_admitted(capture.captured_fourcc)
        && size_admitted(capture.size)
        && rate_admitted(capture.rate)
}

/// Freeze a RIFE plan using the resolved capture, never a draft profile.
pub(crate) fn plan_for_capture(
    mode: FrameGenerationMode,
    inventory: &GpuInventory,
    explicit_uuid: Option<[u8; 16]>,
    capture: CaptureMode,
    install: &VerifiedRifeInstall,
) -> Result<FrameGenerationPlan, FrameGenerationUnavailable> {
    if !capture_admitted(capture) {
        return Err(FrameGenerationUnavailable::IncompatibleCapture);
    }
    FrameGenerationPlan::new(
        mode,
        inventory.resolve(explicit_uuid)?.uuid,
        capture.rate,
        install.clone(),
    )
}

/// The file route has no capture device and never downloads RIFE. Its probe
/// and verification run before the GPUI route starts.
pub fn plan_for_qualification(
    mode: FrameGenerationMode,
    video: &QualificationVideo,
) -> Result<FrameGenerationPlan, FrameGenerationUnavailable> {
    if mode == FrameGenerationMode::Off {
        return Err(FrameGenerationUnavailable::Unsupported);
    }
    let install = super::rife_install::load()
        .map_err(|_| FrameGenerationUnavailable::InvalidInstall)?
        .ok_or(FrameGenerationUnavailable::MissingInstall)?;
    qualification_plan(mode, &probe()?, video, install)
}

fn qualification_plan(
    mode: FrameGenerationMode,
    inventory: &GpuInventory,
    video: &QualificationVideo,
    install: VerifiedRifeInstall,
) -> Result<FrameGenerationPlan, FrameGenerationUnavailable> {
    if !size_admitted(video.size()) || !rate_admitted(video.rate()) {
        return Err(FrameGenerationUnavailable::IncompatibleCapture);
    }
    FrameGenerationPlan::new(mode, inventory.unique_device()?.uuid, video.rate(), install)
}

#[cfg(test)]
pub(crate) fn fixture_plan(mode: FrameGenerationMode, rate: FrameRate) -> FrameGenerationPlan {
    FrameGenerationPlan::new(
        mode,
        [0x5a; 16],
        rate,
        super::rife_install::fixture_install(),
    )
    .expect("test fixtures require an active mode and an admitted rate")
}

// ---------------------------------------------------------------------------
// Ash probe
// ---------------------------------------------------------------------------

/// Enumerate eligible adapters through the host's dynamic Vulkan loader.
/// Blocking and allocation-light: call it off the GPUI thread. No SDK, layer or
/// extension is loaded, and the instance is destroyed on every return path.
pub fn probe() -> Result<GpuInventory, FrameGenerationUnavailable> {
    // SAFETY: `dlopen`ing the host loader; every function pointer derived from
    // this entry is only used while `entry` is alive.
    let entry =
        unsafe { ash::Entry::load() }.map_err(|_| FrameGenerationUnavailable::MissingLoader)?;
    let application = c"Furami frame generation probe";
    let engine = c"Furami";
    let application_info = vk::ApplicationInfo::default()
        .application_name(application)
        .application_version(0)
        .engine_name(engine)
        .engine_version(0)
        .api_version(vk::make_api_version(0, 1, 1, 0));
    let create_info = vk::InstanceCreateInfo::default().application_info(&application_info);
    // SAFETY: no layers or extensions are requested, and `create_info` only
    // borrows `application_info` for the duration of the call.
    let instance = unsafe { entry.create_instance(&create_info, None) }
        .map_err(|_| FrameGenerationUnavailable::ProbeFailed)?;
    let candidates = collect_candidates(&instance);
    // SAFETY: every query against this instance is finished and the returned
    // inventory owns no Vulkan handle.
    unsafe { instance.destroy_instance(None) };
    Ok(GpuInventory {
        candidates: candidates?,
    })
}

fn collect_candidates(
    instance: &ash::Instance,
) -> Result<Vec<GpuCandidate>, FrameGenerationUnavailable> {
    // SAFETY: `instance` is alive for this call.
    let devices = unsafe { instance.enumerate_physical_devices() }
        .map_err(|_| FrameGenerationUnavailable::ProbeFailed)?;
    let mut candidates = Vec::with_capacity(devices.len());
    for device in devices {
        if let Some(candidate) = candidate(instance, device) {
            candidates.push(candidate);
        }
    }
    Ok(candidates)
}

fn candidate(instance: &ash::Instance, device: vk::PhysicalDevice) -> Option<GpuCandidate> {
    // SAFETY: `device` was enumerated from this live instance.
    let base = unsafe { instance.get_physical_device_properties(device) };
    if !matches!(
        base.device_type,
        vk::PhysicalDeviceType::INTEGRATED_GPU | vk::PhysicalDeviceType::DISCRETE_GPU
    ) {
        return None;
    }
    let mut identifier = vk::PhysicalDeviceIDProperties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut identifier);
    // SAFETY: this instance was created for Vulkan 1.1 and `properties` only
    // borrows stack values that outlive the call.
    unsafe { instance.get_physical_device_properties2(device, &mut properties) };
    let uuid = identifier.device_uuid;
    if uuid == [0; 16] {
        return None;
    }
    let name = base
        .device_name_as_c_str()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(GpuCandidate { uuid, name })
}

#[cfg(test)]
pub(crate) fn fixture_inventory(uuids: &[[u8; 16]]) -> GpuInventory {
    GpuInventory {
        candidates: uuids
            .iter()
            .map(|&uuid| GpuCandidate {
                uuid,
                name: "Test GPU".into(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::rife_install::fixture_install;
    use super::{fixture_inventory as inventory, *};

    fn capture(fourcc: [u8; 4], width: u32, height: u32, num: u32, den: u32) -> CaptureMode {
        CaptureMode {
            captured_fourcc: CapturedFourCc::from_bytes(fourcc),
            size: FrameSize::new(width, height).unwrap(),
            rate: FrameRate::new(num, den).unwrap(),
        }
    }

    fn qualification_video(width: u32, height: u32, num: u32, den: u32) -> QualificationVideo {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "furami-framegen-{}-{unique}-{width}x{height}-{num}-{den}.y4m",
            std::process::id()
        ));
        std::fs::write(
            &path,
            format!("YUV4MPEG2 W{width} H{height} F{num}:{den} Ip C420jpeg\n"),
        )
        .unwrap();
        let video = QualificationVideo::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        video
    }

    #[test]
    fn frame_generation_modes_expose_stable_tokens_and_labels() {
        assert_eq!(FrameGenerationMode::default(), FrameGenerationMode::Off);
        let expected = [("off", "Off", None), ("2x", "2× — Experimental", Some(2))];
        assert_eq!(FrameGenerationMode::ALL.len(), expected.len());
        for (mode, (token, label, multiplier)) in FrameGenerationMode::ALL.into_iter().zip(expected)
        {
            assert_eq!(mode.token(), token);
            assert_eq!(mode.label(), label);
            assert_eq!(mode.multiplier(), multiplier);
            assert_eq!(FrameGenerationMode::from_token(token), Some(mode));
            assert_eq!(
                FrameGenerationMode::from_token(&token.to_ascii_uppercase()),
                Some(mode)
            );
            assert_eq!(
                serde_json::to_string(&mode).unwrap(),
                format!("\"{token}\"")
            );
        }
        for token in ["", "auto", "amd", "nvidia", "intel", "2x ", "4x"] {
            assert_eq!(FrameGenerationMode::from_token(token), None);
        }
    }

    #[test]
    fn frame_generation_plan_rejects_off_nil_uuid_and_unadmitted_rates() {
        let rate = FrameRate::new(60, 1).unwrap();
        for (mode, uuid, rate) in [
            (FrameGenerationMode::Off, [1; 16], rate),
            (FrameGenerationMode::Twice, [0; 16], rate),
            (
                FrameGenerationMode::Twice,
                [1; 16],
                FrameRate::new(24, 1).unwrap(),
            ),
        ] {
            assert_eq!(
                FrameGenerationPlan::new(mode, uuid, rate, fixture_install()),
                Err(FrameGenerationUnavailable::Unsupported)
            );
        }
    }

    #[test]
    fn frame_generation_filter_spec_freezes_uuid_rational_and_verified_descriptors() {
        let install = fixture_install();
        let [helper_fd, param_fd, model_fd] = install.raw_fds();
        let plan = FrameGenerationPlan::new(
            FrameGenerationMode::Twice,
            [0xab; 16],
            FrameRate::new(60000, 1001).unwrap(),
            install,
        )
        .unwrap();
        assert_eq!(
            plan.filter_spec(),
            format!(
                "@furami-framegen:lavfi=[furami_framegen=multiplier=2:device=abababab-abab-abab-abab-abababababab:rate_num=60000:rate_den=1001:\
                 helper_fd={helper_fd}:param_fd={param_fd}:model_fd={model_fd}]"
            )
        );
        let report = serde_json::to_value(&plan).unwrap();
        assert!(report.get("install").is_none());
    }

    #[test]
    fn framegen_profile_is_frozen_per_plan_without_changing_cadence() {
        let rate = FrameRate::new(30, 1).unwrap();
        let base = fixture_plan(FrameGenerationMode::Twice, rate);
        assert_eq!(base.inference_profile(), None);
        for (performance, upscaling, profile, value) in [
            (false, false, InferenceProfile::Normal, 1),
            (true, false, InferenceProfile::Performance, 2),
            (false, true, InferenceProfile::NormalUpscaled, 3),
            (true, true, InferenceProfile::PerformanceUpscaled, 4),
        ] {
            assert_eq!(
                InferenceProfile::from_options(performance, upscaling),
                profile
            );
            assert_eq!(profile.performance(), performance);
            assert_eq!(profile.upscaling(), upscaling);
            let plan = base.clone().with_inference_profile(profile);
            assert_eq!(plan.inference_profile(), Some(profile));
            assert_eq!(plan.mode(), FrameGenerationMode::Twice);
            assert_eq!(plan.input_rate(), rate);
            assert_eq!(
                plan.filter_spec(),
                base.filter_spec().replace(
                    "multiplier=2:",
                    &format!("multiplier=2:inference_profile={value}:"),
                )
            );
        }
    }

    #[test]
    fn frame_generation_capture_admits_only_the_four_rationals() {
        let inventory = inventory(&[[0x21; 16]]);
        let install = fixture_install();
        let mode = FrameGenerationMode::Twice;
        for (num, den) in ADMITTED_RATES {
            let plan = plan_for_capture(
                mode,
                &inventory,
                None,
                capture(*b"NV12", 1280, 720, num, den),
                &install,
            )
            .unwrap();
            assert_eq!(plan.mode(), mode);
            assert_eq!(plan.device_uuid(), [0x21; 16]);
            assert_eq!(plan.input_rate(), FrameRate::new(num, den).unwrap());
        }
        for (num, den) in [(24, 1), (50, 1), (25, 1), (120, 1), (59, 1)] {
            assert_eq!(
                plan_for_capture(
                    FrameGenerationMode::Twice,
                    &inventory,
                    None,
                    capture(*b"NV12", 1280, 720, num, den),
                    &install,
                ),
                Err(FrameGenerationUnavailable::IncompatibleCapture)
            );
        }
    }

    #[test]
    fn frame_generation_capture_requires_even_bounded_formats() {
        let inventory = inventory(&[[1; 16]]);
        let install = fixture_install();
        let admitted = |fourcc: [u8; 4], width, height| {
            plan_for_capture(
                FrameGenerationMode::Twice,
                &inventory,
                None,
                capture(fourcc, width, height, 60, 1),
                &install,
            )
            .is_ok()
        };
        assert!(admitted(*b"NV12", 2560, 1440));
        assert!(admitted(*b"NV12", 3840, 2160));
        assert!(admitted(*b"YUYV", 1280, 720));
        assert!(admitted(*b"MJPG", 640, 360));
        assert!(admitted(*b"NV12", 6_710_886, 4));
        assert!(!admitted(*b"NV12", 6_710_888, 4));
        assert!(!admitted(*b"NV12", 65_536, 65_538));
        assert!(!admitted(*b"NV12", 1279, 720));
        assert!(!admitted(*b"NV12", 1280, 721));
        assert!(!admitted(*b"YU12", 1280, 720));
        assert!(!admitted(*b"RGB3", 1280, 720));
    }

    #[test]
    fn frame_generation_never_chooses_silently_between_adapters() {
        let install = fixture_install();
        let mode = FrameGenerationMode::Twice;
        let capture = capture(*b"NV12", 1280, 720, 60, 1);
        assert_eq!(
            plan_for_capture(mode, &inventory(&[]), None, capture, &install),
            Err(FrameGenerationUnavailable::MissingGpu)
        );
        assert_eq!(
            plan_for_capture(
                mode,
                &inventory(&[[1; 16], [2; 16]]),
                None,
                capture,
                &install
            ),
            Err(FrameGenerationUnavailable::AmbiguousGpu)
        );
        let second = [2; 16];
        let plan = plan_for_capture(
            mode,
            &inventory(&[[1; 16], second]),
            Some(second),
            capture,
            &install,
        )
        .unwrap();
        assert_eq!(plan.device_uuid(), second);
        assert!(
            plan.filter_spec()
                .contains(&format!("device={}", plan.uuid_string()))
        );
        assert_eq!(
            plan_for_capture(
                mode,
                &inventory(&[[1; 16]]),
                Some(second),
                capture,
                &install
            ),
            Err(FrameGenerationUnavailable::SelectedGpuMissing)
        );
    }

    #[test]
    fn frame_generation_rejects_duplicate_device_uuids_and_keeps_unique_choice() {
        let install = fixture_install();
        let capture = capture(*b"NV12", 1280, 720, 60, 1);
        let duplicated = [1; 16];
        let unique = [3; 16];

        let ambiguous = inventory(&[duplicated, duplicated, unique]);
        assert_eq!(ambiguous.candidates().len(), 1);
        assert_eq!(ambiguous.candidates()[0].uuid(), unique);
        assert_eq!(
            plan_for_capture(
                FrameGenerationMode::Twice,
                &ambiguous,
                None,
                capture,
                &install
            ),
            Err(FrameGenerationUnavailable::AmbiguousGpu)
        );
        assert_eq!(
            plan_for_capture(
                FrameGenerationMode::Twice,
                &ambiguous,
                Some(duplicated),
                capture,
                &install
            ),
            Err(FrameGenerationUnavailable::AmbiguousGpu)
        );
        let plan = plan_for_capture(
            FrameGenerationMode::Twice,
            &ambiguous,
            Some(unique),
            capture,
            &install,
        )
        .unwrap();
        assert_eq!(plan.device_uuid(), unique);

        let only_duplicates = inventory(&[duplicated, duplicated]);
        assert!(only_duplicates.candidates().is_empty());
        assert_eq!(
            plan_for_capture(
                FrameGenerationMode::Twice,
                &only_duplicates,
                None,
                capture,
                &install
            ),
            Err(FrameGenerationUnavailable::AmbiguousGpu)
        );
        assert_eq!(
            plan_for_capture(
                FrameGenerationMode::Twice,
                &only_duplicates,
                Some(duplicated),
                capture,
                &install
            ),
            Err(FrameGenerationUnavailable::AmbiguousGpu)
        );
    }

    #[test]
    fn frame_generation_qualification_admits_fixture_tuples_only() {
        let inventory = inventory(&[[0xb2; 16]]);
        for (width, height, num, den) in [
            (640, 360, 60, 1),
            (320, 180, 30, 1),
            (1280, 720, 30000, 1001),
            (1920, 1080, 60000, 1001),
            (2560, 1440, 60, 1),
            (3840, 2160, 60, 1),
        ] {
            assert!(
                qualification_plan(
                    FrameGenerationMode::Twice,
                    &inventory,
                    &qualification_video(width, height, num, den),
                    fixture_install(),
                )
                .is_ok(),
                "{width}x{height}@{num}/{den} should be admitted"
            );
        }
        for (width, height, num, den) in [
            (8192, 4096, 60, 1),
            (640, 361, 60, 1),
            (640, 360, 24, 1),
            (640, 360, 48, 1),
        ] {
            assert_eq!(
                qualification_plan(
                    FrameGenerationMode::Twice,
                    &inventory,
                    &qualification_video(width, height, num, den),
                    fixture_install(),
                ),
                Err(FrameGenerationUnavailable::IncompatibleCapture),
                "{width}x{height}@{num}/{den} should be refused"
            );
        }
    }

    #[test]
    fn frame_generation_unavailable_reasons_and_statuses_have_stable_tokens() {
        let reasons = [
            (FrameGenerationUnavailable::MissingLoader, "missing_loader"),
            (FrameGenerationUnavailable::ProbeFailed, "probe_failed"),
            (FrameGenerationUnavailable::MissingGpu, "missing_gpu"),
            (FrameGenerationUnavailable::AmbiguousGpu, "ambiguous_gpu"),
            (
                FrameGenerationUnavailable::SelectedGpuMissing,
                "selected_gpu_missing",
            ),
            (FrameGenerationUnavailable::StaleProbe, "stale_probe"),
            (
                FrameGenerationUnavailable::IncompatibleCapture,
                "incompatible_capture",
            ),
            (
                FrameGenerationUnavailable::MissingInstall,
                "missing_install",
            ),
            (
                FrameGenerationUnavailable::InvalidInstall,
                "invalid_install",
            ),
            (FrameGenerationUnavailable::Unsupported, "unsupported"),
            (FrameGenerationUnavailable::Overload, "overload"),
            (FrameGenerationUnavailable::Failed, "failed"),
            (FrameGenerationUnavailable::Unattested, "unattested"),
            (
                FrameGenerationUnavailable::NativeProofLost,
                "native_proof_lost",
            ),
        ];
        for (reason, token) in reasons {
            assert_eq!(reason.token(), token);
            assert_eq!(
                serde_json::to_string(&reason).unwrap(),
                format!("\"{token}\"")
            );
            assert_eq!(reason.to_string(), reason.label());
            assert!(!reason.label().is_empty());
        }

        assert_eq!(FrameGenerationStatus::default(), FrameGenerationStatus::Off);
        let states = [
            (FrameGenerationStatus::Off, "off", None),
            (FrameGenerationStatus::Starting, "starting", None),
            (
                FrameGenerationStatus::WaitingForRepeatedFrames,
                "waiting_for_repeated_frames",
                None,
            ),
            (
                FrameGenerationStatus::WaitingForMotion,
                "waiting_for_motion",
                None,
            ),
            (FrameGenerationStatus::Generating, "generating", None),
            (
                FrameGenerationStatus::Unavailable(FrameGenerationUnavailable::MissingGpu),
                "unavailable",
                Some(FrameGenerationUnavailable::MissingGpu),
            ),
        ];
        for (status, token, reason) in states {
            assert_eq!(status.token(), token);
            assert_eq!(status.reason(), reason);
            assert!(!status.label().is_empty());
        }
        assert_eq!(
            serde_json::to_string(&FrameGenerationStatus::Off).unwrap(),
            r#"{"state":"off"}"#
        );
        assert_eq!(
            serde_json::to_string(&FrameGenerationStatus::Unavailable(
                FrameGenerationUnavailable::MissingGpu
            ))
            .unwrap(),
            r#"{"state":"unavailable","reason":"missing_gpu"}"#
        );
        assert_eq!(
            serde_json::to_string(&FrameGenerationStatus::WaitingForMotion).unwrap(),
            r#"{"state":"waiting_for_motion"}"#
        );
        let parsed: FrameGenerationStatus =
            serde_json::from_str(r#"{"state":"unavailable","reason":"ambiguous_gpu"}"#).unwrap();
        assert_eq!(
            parsed,
            FrameGenerationStatus::Unavailable(FrameGenerationUnavailable::AmbiguousGpu)
        );
    }
}
