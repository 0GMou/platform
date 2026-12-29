//! Failures that the learner can see. The interface has a message for each code in every language.

use std::fmt;

use serde_json::{Value, json};

macro_rules! codes {
    ($($variant:ident $name:literal $status:literal)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Code { $($variant),* }

        impl Code {
            pub const ALL: &[Code] = &[$(Code::$variant),*];

            pub fn name(self) -> &'static str {
                match self { $(Code::$variant => $name),* }
            }

            /// Status of the HTTP response.
            pub fn status(self) -> u16 {
                match self { $(Code::$variant => $status),* }
            }
        }
    };
}

codes! {
    // Requests.
    InvalidRequest "invalid-request" 400
    NotFound "not-found" 404
    NoSession "no-session" 403
    Busy "busy" 409
    // Catalogs.
    InvalidAddress "invalid-address" 400
    AlreadyLinked "already-linked" 409
    Offline "offline" 502
    Refused "refused" 502
    NoCatalog "no-catalog" 502
    InvalidIndex "invalid-index" 502
    UnreadableEntries "unreadable-entries" 502
    // Certifications.
    IncompatibleStandard "incompatible-standard" 409
    TooLarge "too-large" 409
    ChangedContent "changed-content" 502
    InvalidCertification "invalid-certification" 409
    NotInCatalogs "not-in-catalogs" 409
    MissingContent "missing-content" 409
    NoPreviousVersion "no-previous-version" 409
    ImpossibleValues "impossible-values" 409
    // Labs.
    InvalidImage "invalid-image" 409
    InstallerImage "installer-image" 409
    PackedImage "packed-image" 409
    ForeignInstaller "foreign-installer" 409
    IgnoredAnswers "ignored-answers" 409
    FailedInstallation "failed-installation" 409
    NoPath "no-path" 409
    NotADisk "not-a-disk" 409
    NotAdmitted "not-admitted" 409
    ChangedImage "changed-image" 409
    NoHypervisor "no-hypervisor" 409
    NoPermission "no-permission" 409
    HyperVNotPrepared "hyper-v-not-prepared" 409
    NoInternet "no-internet" 409
    NoKvm "no-kvm" 409
    NoKvmPermission "no-kvm-permission" 409
    NoKvmInternet "no-kvm-internet" 409
    NoContainers "no-containers" 409
    // The one of a lab that is already made.
    ClosedEngine "closed-engine" 409
    NoContainerInternet "no-container-internet" 409
    NoPages "no-pages" 409
    NetworkInUse "network-in-use" 409
    // Other computers.
    NoConnection "no-connection" 409
    NoKeyStore "no-key-store" 409
    NoKey "no-key" 409
    Unreachable "unreachable" 502
    UnknownCertificate "unknown-certificate" 409
    NoCml "no-cml" 409
    NoCmlAccess "no-cml-access" 409
    NoDevice "no-device" 409
    NoCmlFiles "no-cml-files" 409
    FailedSimulator "failed-simulator" 409
    NoProxmox "no-proxmox" 409
    NoProxmoxAccess "no-proxmox-access" 409
    NoProxmoxPermission "no-proxmox-permission" 409
    ProxmoxLock "proxmox-lock" 409
    ProxmoxBackup "proxmox-backup" 409
    Cloud "cloud" 502
    CloudLimit "cloud-limit" 409
    CloudBusy "cloud-busy" 409
    OldAnswer "old-answer" 409
    FreeLimit "free-limit" 409
    NoQuota "no-quota" 409
    CostNotAccepted "cost-not-accepted" 409
    SpendingLimit "spending-limit" 409
    UnclearResources "unclear-resources" 409
    DamagedSpace "damaged-space" 409
    NotKept "not-kept" 409
    MissingResource "missing-resource" 409
    RolesInAccount "roles-in-account" 409
    // The certification asks for something that manages permissions, or that cannot be without them.
    RefusedKind "refused-kind" 409
    NoCloudAccess "no-cloud-access" 409
    WrongClock "wrong-clock" 409
    NoCloudPermission "no-cloud-permission" 409
    NoCloudPlace "no-cloud-place" 409
    NoEnvironment "no-environment" 409
    NoAccessTool "no-access-tool" 409
    Hypervisor "hypervisor" 502
    NoAnswer "no-answer" 502
    // Its license does not admit more machines that are on.
    FullSimulator "full-simulator" 409
    // The learner has put a password that nobody else knows.
    Locked "locked" 409
    MissingMachine "missing-machine" 409
    // The computer cannot go on with what the machines had in it when they were saved.
    LostMemory "lost-memory" 409
    // Another program has it open.
    DiskInUse "disk-in-use" 409
    NotSupported "not-supported" 409
    NotEnoughMemory "not-enough-memory" 409
    NotEnoughProcessors "not-enough-processors" 409
    // That of another computer, which is only known when it is asked.
    OldProcessor "old-processor" 409
    NotEnoughDisk "not-enough-disk" 409
    StepFailed "step-failed" 409
    InvalidData "invalid-data" 400
    NoData "no-data" 409
    NotReleased "not-released" 409
    OtherVersion "other-version" 409
    LabsExist "labs-exist" 409
    // Mock exams.
    ExamOpen "exam-open" 409
    NoCut "no-cut" 409
    Cancelled "cancelled" 409
    // Backups.
    InvalidBackup "invalid-backup" 400
    NewerData "newer-data" 409
    // This computer.
    FolderTaken "folder-taken" 409
    Unexpected "unexpected" 500
    Storage "storage" 500
    Files "files" 500
    Interrupted "interrupted" 500
    // The lab had to end going back to a point first.
    WentBack "went-back" 409
}

#[derive(Clone, Debug)]
pub struct Error {
    pub code: Code,
    /// Technical detail, without translation.
    pub detail: String,
    /// What the message for the learner needs, if anything.
    pub facts: Value,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(code: Code, detail: impl fmt::Display) -> Self {
        Error {
            code,
            detail: detail.to_string(),
            facts: Value::Null,
        }
    }

    pub fn with(self, facts: Value) -> Self {
        Error { facts, ..self }
    }

    /// From a failure of the program itself, with what it says.
    pub fn from_panic(panic: &(dyn std::any::Any + Send)) -> Self {
        let text = panic.downcast_ref::<String>().map(String::as_str);
        let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
        Error::new(Code::Unexpected, text.unwrap_or_default())
    }

    /// As the interface receives it.
    pub fn view(&self) -> Value {
        json!({ "error": self.code.name(), "detail": self.detail, "facts": self.facts })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: {}", self.code.name(), self.detail)
    }
}

impl From<Code> for Error {
    fn from(code: Code) -> Self {
        Error::new(code, "")
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Error::new(Code::Storage, error)
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::new(Code::Files, error)
    }
}

impl From<disk::Error> for Error {
    fn from(error: disk::Error) -> Self {
        let code = match error {
            disk::Error::Invalid(_) => Code::InvalidImage,
            disk::Error::NotADisk => Code::NotADisk,
            disk::Error::Packed => Code::PackedImage,
            disk::Error::Files(_) => Code::Files,
        };
        Error::new(code, error)
    }
}

impl From<signatures::Error> for Error {
    fn from(error: signatures::Error) -> Self {
        let code = match error {
            signatures::Error::NotMade => Code::NoKeyStore,
            signatures::Error::BadKey(_) => Code::NoKey,
        };
        Error::new(code, error)
    }
}

impl From<web_server::Error> for Error {
    fn from(error: web_server::Error) -> Self {
        let code = match error {
            web_server::Error::TooLarge(_) => Code::TooLarge,
            web_server::Error::Invalid(_) => Code::InvalidRequest,
            web_server::Error::Files(_) => Code::Files,
        };
        Error::new(code, error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Error::new(Code::InvalidRequest, error)
    }
}
