//! Which registered tools Eevee can actually run — the one table both halves
//! of the system read.
//!
//! # What was wrong
//!
//! `ToolAvailability` was a field set by hand on each descriptor, while the
//! thing that actually runs a tool — a match arm in the desktop app's
//! `goal_tools::execute_tool_inner` — lived in a different crate with no link
//! back. Nothing made the two agree. A descriptor could claim `Available`, be
//! projected to the planner, be selected by the model, and only then die at
//! `executor_not_migrated`, having already spent a planning round and a step.
//! `eevee.presentation.show_surface` did exactly that in the shipped tree, and
//! the guard test could not see it because the guard test was a hand-written
//! list of the tools someone had remembered to mark unavailable.
//!
//! # The crate boundary, and why this is an enum of identities
//!
//! The registry lives in this crate; the executors live in `apps/desktop`,
//! which depends on this crate. That dependency cannot be reversed, so the
//! table cannot name functions — a runtime-side table of `fn` pointers would
//! require the library to import the app. It names *identities* instead, and
//! each side is then bound to it by the compiler:
//!
//! * this crate derives every descriptor's availability from
//!   [`ExecutorBackedTool`] (see `tool_registry::registered_executor_availability`),
//!   so `ToolAvailability::Available` can no longer be written by hand; and
//! * the app dispatches by matching on [`ExecutorBackedTool`] **exhaustively**,
//!   so adding a variant here does not compile until an executor for it exists.
//!
//! The two failure modes are therefore asymmetric on purpose. Adding a
//! descriptor and forgetting to add a variant leaves the tool `Unavailable` —
//! fail-closed, the direction that is safe. Adding a variant and forgetting the
//! executor does not build. There is no third path by which a tool can claim it
//! is able to run.

/// The executor that actually runs a tool.
///
/// Two, not one, because briefing navigation carries its own approval binding,
/// receipt shape and visibility verification, and runs through
/// `briefing_navigation` rather than the generic goal-tool executor. Recording
/// that here keeps the routing decision derived from the same table as
/// availability instead of being a string comparison at the call site.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ToolExecutorRoute {
    /// `goal_tools::execute_tool_inner` in `apps/desktop`.
    GoalTools,
    /// `briefing_navigation::execute_registered_briefing_navigation` in
    /// `apps/desktop`.
    BriefingNavigation,
    /// `presentation_bridge::execute_registered_presentation` in `apps/desktop`.
    ///
    /// Its own route rather than a branch inside `GoalTools` because it is the
    /// only one that finishes outside this process: it asks the webview to show
    /// something and waits to be told whether it did.
    Presentation,
    /// The tools that drive a Hermes worker agent — the content crew and the
    /// debugging specialist, in `apps/desktop`.
    ///
    /// Separate because these dispatch real agents rather than running inline:
    /// they need the app handle and the agent runtime, and they run for minutes
    /// rather than milliseconds.
    ContentPipeline,
}

/// A registered tool that has a real executor behind it.
///
/// Membership here is what makes a descriptor available. See the module docs
/// for why this is an enum of tool identities rather than a table of functions.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ExecutorBackedTool {
    RuntimeInspect,
    ApplicationOpen,
    BriefingPresent,
    /// Put one supporting read-only view on screen beside the reply.
    ///
    /// The odd one out, and worth knowing why: every other executor here
    /// finishes inside this process, whereas the half of this one that puts
    /// pixels on screen is the webview. So it is the only tool whose result
    /// depends on something outside the runtime answering — see
    /// `presentation_bridge`, which waits for that answer rather than assuming
    /// it. Reporting "shown" without having been told so would be a lie in a
    /// new place, which is exactly why this stayed unavailable for so long.
    PresentationShowSurface,
    /// Reach the owner over iMessage when he is not at the app.
    ///
    /// Inward reporting, not going-out-as-him: the pipeline script this
    /// executes pins the recipient to the owner's own handle, so the tool
    /// cannot address anyone else and therefore needs no approval. Quiet
    /// hours are enforced by the same script — a text sent between midnight
    /// and eight queues and is delivered in the morning, unless her judgment
    /// says life-safety and she passes the urgent flag.
    OwnerText,
    /// Remember where he is, so nearby search and weather stop refusing.
    ///
    /// `set_owner_location` existed with no caller, and the only path to it was
    /// four literal sentence prefixes ("set my location to …") on a command
    /// route nothing reached — `user.md` says so in its own placeholder. So the
    /// value stayed `None` forever and every places or weather lookup answered
    /// "Eevee does not know where you are".
    OwnerSetLocation,
    /// Cut in on him with something that will not keep.
    OwnerInterject,
    /// Open one named page and read it. The companion to the search tool.
    WebReadPage,
    /// Run a snippet to work something out rather than guess.
    CodeRun,
    /// A view she composed out of primitives.
    ///
    /// Registering the descriptor is not enough to make a tool exist: this enum
    /// is what `registered_executor_availability` consults, and a tool absent
    /// from it is permanently `Unavailable` — which filters it out of the
    /// conversational manifest before she ever sees it. The enum's own header
    /// says so about the content crew, and the widget engine walked into it
    /// anyway: fully built, fully tested, and uncallable.
    PresentationCompose,
    /// Create a durable, local-only campaign brief and creative specifications
    /// in the Marketing workspace. No provider call, spend, or publication.
    MarketingCreateCampaignDraft,
    GoalWriteArtifact,
    WorkspaceReadFile,
    HermesConnectivity,
    /// The content crew's three tools — Scout sourcing, Remy editing and
    /// publishing, Ada reading the channel report.
    ///
    /// They had descriptors and executors and no entry here, and this enum is
    /// what `registered_executor_availability` consults: absent from it, a tool
    /// is permanently `Unavailable`, which filters it out of the conversational
    /// manifest before Eevee ever sees it. Scout genuinely worked — seven
    /// voice-initiated runs on 2026-07-25 that produced real project folders —
    /// and then a commit pruned the frontend dispatch that reached it. The
    /// registry-derived replacement could not fill the gap because of this
    /// missing line, so the crew went quiet without a single error anywhere.
    RankforgeProduceDraft,
    RankforgePublish,
    RankforgeChannelReport,
    RankforgeCrewStatus,
    RankforgeChannelStatus,
    EngineerInvestigate,
    CurrentInformationLookup,
    /// Look up what Eevee already knows.
    ///
    /// Recall reaches the model today only as two pre-selected arrays chosen
    /// by substring overlap against the current utterance. That answers "what
    /// is probably relevant"; it cannot answer "what did he tell me about the
    /// roof", because nothing lets the model ask a question of its own.
    MemoryRecall,
    // The world outside the machine. Both are read-only, need no approval, and
    // take structured arguments only — coordinates, a radius, a search phrase —
    // for the same reason the machine read tier does: untrusted provider text
    // comes back into the context that emits these calls, so there must be no
    // field in which a restaurant's name can become execution.
    //
    // Neither speaks or raises a surface. They answer a question that was
    // asked, and the quiet-hours gate stays where it already is, on the paths
    // that interrupt.
    WeatherForecast,
    PlacesSearch,
    // The ungated read tier. Every one of these is `ApprovalRequirement::Never`
    // and `ToolRisk::ReadOnly`, and every one takes structured arguments — a
    // path, a glob, a regex, a PID, a line count — and never a command string.
    // That is the security property, not a style preference: untrusted article
    // text enters the same context that emits these calls, so there must be no
    // field in which prose from a news headline can become execution.
    MachineReadFile,
    MachineSearchFiles,
    MachineListDirectory,
    MachineListProcesses,
    MachineMemoryPressure,
    MachineGitHistory,
    /// What is in front of the owner right now, and for how long.
    ///
    /// Reads the sampler's record rather than taking a fresh sample, which is
    /// the only way to answer "fifty-two minutes" at all: dwell is a fact about
    /// a span of time, and no single observation contains one.
    MachineCurrentActivity,
    /// What a window of that record adds up to.
    MachineActivitySummary,
    /// One frame of his screen, read once because he asked a question about it.
    ///
    /// The strongest capability in this tier and the one the kill switch most
    /// needs to govern: the sampler records that Xcode was in front, this reads
    /// what is *in* it. Membership here is what applies the switch and the
    /// append-only record — and unlike the sampler, what comes back is
    /// untrusted third-party text, because whatever is on screen was written by
    /// whoever wrote it. See `eevee_runtime::vision`.
    MachineLookAtScreen,
    /// Focus metadata from macOS Accessibility, without reading field values.
    MachineInspectUi,
    /// One bounded input event posted to the exact frontmost application.
    MachineUiAction,
    /// A whole session driving one named application with addressed events.
    ///
    /// The wider sibling of `MachineUiAction`. Where that posts one event to
    /// whatever is frontmost via the shared HID stream, this attaches to one
    /// application and posts to its process directly — the owner's own cursor
    /// stays his, and a click cannot stray into another app. It lives in this
    /// tier for the same two reasons everything here does: the kill switch, and
    /// the append-only record. Driving the owner's machine is exactly the
    /// capability he must be able to switch off in one place and read back
    /// afterwards.
    MachineDriveApp,
    /// A task-scoped browser session in Eevee's dedicated Chrome profile.
    ///
    /// Unlike `MachineDriveApp`, this uses Chrome's own debugging protocol:
    /// Connor's cursor and personal Chrome remain untouched, tabs carry durable
    /// task ownership, navigation is domain-confined, and every posted action
    /// is observed before it can be reported complete.
    MachineComputerSession,
    /// What came in on his email and his texts, ranked, while he was away.
    ///
    /// In this tier for the same two reasons everything else here is — the kill
    /// switch, and the append-only record — and it needs both more than most:
    /// an assistant reading his mail is exactly the capability he must be able
    /// to switch off in one place and audit afterwards. Read-only in the strong
    /// sense: nothing under it marks a message read.
    ///
    /// What comes back is untrusted, and more so than the rest of the tier. A
    /// filesystem read returns his own files; this returns text written by
    /// people who want something from him.
    InboxTriage,
    // The self-care tier, built on the two above. Named `eevee.care.*` rather
    // than `eevee.machine.*` because what they are about is the owner, not the
    // machine — but they are inside `is_machine_access` all the same, since the
    // properties that make a standing watch acceptable are exactly the ones
    // they need: the kill switch, and the append-only record. An owner who
    // switches observation off has not agreed to Eevee still deriving how long
    // he has been at his desk from what she saw yesterday.
    //
    // None of the three takes a path, a PID, or any free text. `log_intake`
    // comes closest and still does not: what was consumed is a closed
    // vocabulary, so there is no field in which a sentence from an article can
    // arrive.
    /// Commit the pooled turns as his voice, because he just said they were his.
    ///
    /// The step passive collection cannot supply. The clips are real turns
    /// through the real microphone; no amount of audio says which of the voices
    /// in a room belongs to the owner, and only he can.
    VoiceLearnMine,
    /// What the activity record implies about the person in front of it.
    CareStatus,
    /// The one thing worth saying about that, or the reason nothing is.
    CareNudge,
    /// Write down something only the owner can know.
    ///
    /// The one tool here that changes durable state, and deliberately not a
    /// `is_machine_mutation` one: it alters nothing on the machine, it records
    /// a sentence the owner just said about himself. Requiring an approval
    /// prompt to write down "I had lunch" would make the feature unusable and
    /// would misuse a gate that exists for irreversible change.
    CareLogIntake,
    /// Reminders. Deliberately NOT in the machine-access tier: they touch
    /// nothing on the machine and read nothing about it — they are a list the
    /// owner dictated, so the kill switch that governs machine access has no
    /// business governing whether he can be told to eat.
    /// Playback control. Not machine access: it drives a music player's own
    /// scripting dictionary and can do nothing else to the machine.
    MediaControl,
    RankforgeCancelRun,
    /// Search the live specialist roster without dispatching anyone.
    AgentFindSpecialists,
    AgentDispatch,
    AgentJobs,
    AgentCancel,
    /// Create and register one local project through Core's typed workspace
    /// registry. Hosted repository creation remains a separate consequence.
    ProjectCreate,
    /// Promote two independently verified repetitions into a versioned skill.
    SkillPromoteVerifiedWorkflow,
    ReminderSet,
    ReminderList,
    ReminderCancel,
    /// What is actually on his day.
    ///
    /// Read-only and ungated, and deliberately NOT in the machine-access tier:
    /// it reads a calendar store, not the machine, so the kill switch that
    /// governs whether Eevee may look at his filesystem has no business
    /// governing whether she may know he has a call at four. Its arguments are
    /// a day count and nothing else — a colleague's meeting title comes *back*
    /// through this tool, so there must be no field in which one could go in.
    CalendarAgenda,
    /// Put something on his calendar.
    ///
    /// The only tool outside the machine-mutation tier that is
    /// `ApprovalRequirement::Always`, and the reason is the same one that gates
    /// a shell command: it changes durable state somewhere he and other people
    /// both look, and an event he did not agree to is one he has to find and
    /// delete. He sees the literal title, the literal time, and any existing
    /// commitment it lands on, and answers for that exact event once.
    CalendarCreateEvent,
    CalendarDeleteEvent,
    // The gated mutation tier. Every one of these is
    // `ApprovalRequirement::Always`, and that approval is the security
    // boundary — which is precisely why `MachineRunShell` may take a command
    // string when nothing in the read tier may. The owner sees the literal
    // command, the literal patch, the process's actual identity, and answers
    // for that exact action once.
    MachineWriteFile,
    MachineRunShell,
    MachineTerminateProcess,
    MachineGitCommit,
    MachineGitPush,
}

impl ExecutorBackedTool {
    /// Every executor-backed tool. This is the lookup table `from_tool_id`
    /// scans, so a variant missing from it reads as "no executor", which leaves
    /// the tool unavailable — the fail-closed direction.
    pub const ALL: [Self; 61] = [
        Self::RuntimeInspect,
        Self::ApplicationOpen,
        Self::BriefingPresent,
        Self::PresentationShowSurface,
        Self::OwnerText,
        Self::OwnerSetLocation,
        Self::OwnerInterject,
        Self::WebReadPage,
        Self::CodeRun,
        Self::PresentationCompose,
        Self::MarketingCreateCampaignDraft,
        Self::GoalWriteArtifact,
        Self::WorkspaceReadFile,
        Self::HermesConnectivity,
        Self::RankforgeProduceDraft,
        Self::RankforgePublish,
        Self::RankforgeChannelReport,
        Self::RankforgeCrewStatus,
        Self::RankforgeChannelStatus,
        Self::EngineerInvestigate,
        Self::CurrentInformationLookup,
        Self::MemoryRecall,
        Self::WeatherForecast,
        Self::PlacesSearch,
        Self::MachineReadFile,
        Self::MachineSearchFiles,
        Self::MachineListDirectory,
        Self::MachineListProcesses,
        Self::MachineMemoryPressure,
        Self::MachineGitHistory,
        Self::MachineCurrentActivity,
        Self::MachineActivitySummary,
        Self::MachineLookAtScreen,
        Self::MachineInspectUi,
        Self::MachineUiAction,
        Self::MachineDriveApp,
        Self::MachineComputerSession,
        Self::InboxTriage,
        Self::VoiceLearnMine,
        Self::CareStatus,
        Self::CareNudge,
        Self::CareLogIntake,
        Self::MediaControl,
        Self::RankforgeCancelRun,
        Self::AgentFindSpecialists,
        Self::AgentDispatch,
        Self::AgentJobs,
        Self::AgentCancel,
        Self::ProjectCreate,
        Self::SkillPromoteVerifiedWorkflow,
        Self::ReminderSet,
        Self::ReminderList,
        Self::ReminderCancel,
        Self::CalendarAgenda,
        Self::CalendarCreateEvent,
        Self::CalendarDeleteEvent,
        Self::MachineWriteFile,
        Self::MachineRunShell,
        Self::MachineTerminateProcess,
        Self::MachineGitCommit,
        Self::MachineGitPush,
    ];

    /// The machine-access surface, both tiers, in one place — so the kill
    /// switch and the audit log are applied by membership rather than by a list
    /// someone has to remember to extend. A mutation is at least as worth
    /// switching off and writing down as a read.
    pub const fn is_machine_access(self) -> bool {
        matches!(
            self,
            Self::MachineReadFile
                | Self::MachineSearchFiles
                | Self::MachineListDirectory
                | Self::MachineListProcesses
                | Self::MachineMemoryPressure
                | Self::MachineGitHistory
                // Continuous observation of the owner's own screen belongs in
                // this set more obviously than anything else in it. Membership
                // is what applies the kill switch and the append-only record,
                // and a standing watch on what he is doing is exactly the
                // capability that must be switchable off and written down.
                | Self::MachineCurrentActivity
                | Self::MachineActivitySummary
                // Reading the screen answers to the same switch as watching it,
                // and more obviously.
                | Self::MachineLookAtScreen
                | Self::MachineInspectUi
                | Self::MachineUiAction
                | Self::MachineDriveApp
                | Self::MachineComputerSession
                // Reading his mail answers to the switch that governs reading
                // his machine, and lands in the same record.
                | Self::InboxTriage
                // The self-care tier reads the same standing watch, so it
                // answers to the same switch and lands in the same record.
                | Self::VoiceLearnMine
                | Self::CareStatus
                | Self::CareNudge
                | Self::CareLogIntake
        ) || self.is_machine_mutation()
    }

    /// The tools that reach a third-party service for facts about the world.
    ///
    /// Grouped for the same reason the machine tier is: they share one executor
    /// entry point, so the rules that apply to every one of them — results are
    /// `untrusted_external`, a missing credential is reported as a missing
    /// credential rather than as an absence of results — are applied once
    /// instead of per tool.
    pub const fn is_outside_world(self) -> bool {
        matches!(self, Self::WeatherForecast | Self::PlacesSearch)
    }

    /// The half of the surface that changes the machine.
    ///
    /// Separate from [`Self::is_machine_access`] because the two tiers differ in
    /// exactly one respect that must never be decided by reading a tool id: a
    /// mutation may not execute without a [`crate::BoundActionAuthorization`]
    /// bound to that exact action, and a read may not require one. Both the
    /// registry guard test and the executor's own refusal read this predicate,
    /// so a new mutation cannot arrive ungated by being forgotten in a list.
    pub const fn is_machine_mutation(self) -> bool {
        matches!(
            self,
            Self::MachineWriteFile
                | Self::MachineRunShell
                | Self::MachineTerminateProcess
                | Self::MachineGitCommit
                | Self::MachineGitPush
        )
    }

    /// The registry id this variant executes. The only place these strings are
    /// written; `default_tool_descriptors` is checked against them by test.
    pub const fn tool_id(self) -> &'static str {
        match self {
            Self::RuntimeInspect => "eevee.runtime.inspect",
            Self::ApplicationOpen => "eevee.application.open",
            Self::BriefingPresent => "eevee.briefing.present",
            Self::PresentationShowSurface => "eevee.presentation.show_surface",
            Self::OwnerText => "eevee.owner.text",
            Self::OwnerSetLocation => "eevee.owner.set_location",
            Self::OwnerInterject => "eevee.owner.interject",
            Self::WebReadPage => "eevee.web.read_page",
            Self::CodeRun => "eevee.code.run",
            Self::PresentationCompose => "eevee.presentation.compose",
            Self::MarketingCreateCampaignDraft => "eevee.marketing.create_campaign_draft",
            Self::GoalWriteArtifact => "eevee.goal.write_artifact",
            Self::WorkspaceReadFile => "eevee.workspace.read_file",
            Self::HermesConnectivity => "eevee.hermes.connectivity",
            Self::RankforgeProduceDraft => "eevee.rankforge.produce_draft",
            Self::RankforgePublish => "eevee.rankforge.publish",
            Self::RankforgeChannelReport => "eevee.rankforge.channel_report",
            Self::RankforgeCrewStatus => "eevee.rankforge.crew_status",
            Self::RankforgeChannelStatus => "eevee.rankforge.channel_status",
            Self::EngineerInvestigate => "eevee.engineer.investigate",
            Self::CurrentInformationLookup => "eevee.current_information.lookup",
            Self::MemoryRecall => "eevee.memory.recall",
            Self::WeatherForecast => "eevee.weather.forecast",
            Self::PlacesSearch => "eevee.places.search",
            Self::MachineReadFile => "eevee.machine.read_file",
            Self::MachineSearchFiles => "eevee.machine.search_files",
            Self::MachineListDirectory => "eevee.machine.list_directory",
            Self::MachineListProcesses => "eevee.machine.list_processes",
            Self::MachineMemoryPressure => "eevee.machine.memory_pressure",
            Self::MachineGitHistory => "eevee.machine.git_history",
            Self::MachineCurrentActivity => "eevee.machine.current_activity",
            Self::MachineActivitySummary => "eevee.machine.activity_summary",
            Self::MachineLookAtScreen => "eevee.machine.look_at_screen",
            Self::MachineInspectUi => "eevee.machine.inspect_ui",
            Self::MachineUiAction => "eevee.machine.ui_action",
            Self::MachineDriveApp => "eevee.machine.drive_app",
            Self::MachineComputerSession => "eevee.machine.computer_session",
            Self::InboxTriage => "eevee.inbox.triage",
            Self::VoiceLearnMine => "eevee.voice.learn_mine",
            Self::CareStatus => "eevee.care.status",
            Self::CareNudge => "eevee.care.nudge",
            Self::CareLogIntake => "eevee.care.log_intake",
            Self::MediaControl => "eevee.media.control",
            Self::RankforgeCancelRun => "eevee.rankforge.cancel_run",
            Self::AgentFindSpecialists => "eevee.agent.find_specialists",
            Self::AgentDispatch => "eevee.agent.dispatch",
            Self::AgentJobs => "eevee.agent.jobs",
            Self::AgentCancel => "eevee.agent.cancel",
            Self::ProjectCreate => "eevee.project.create",
            Self::SkillPromoteVerifiedWorkflow => "eevee.skill.promote_verified_workflow",
            Self::ReminderSet => "eevee.reminder.set",
            Self::ReminderList => "eevee.reminder.list",
            Self::ReminderCancel => "eevee.reminder.cancel",
            Self::CalendarAgenda => "eevee.calendar.agenda",
            Self::CalendarCreateEvent => "eevee.calendar.create_event",
            Self::CalendarDeleteEvent => "eevee.calendar.delete_event",
            Self::MachineWriteFile => "eevee.machine.write_file",
            Self::MachineRunShell => "eevee.machine.run_shell",
            Self::MachineTerminateProcess => "eevee.machine.terminate_process",
            Self::MachineGitCommit => "eevee.machine.git_commit",
            Self::MachineGitPush => "eevee.machine.git_push",
        }
    }

    /// `Some` exactly when something can run `tool_id`.
    pub fn from_tool_id(tool_id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.tool_id() == tool_id)
    }

    /// Tools whose executor lives in the Hermes child rather than in Rust.
    ///
    /// `eevee.desktop.navigate` has a descriptor here and its implementation is
    /// `eevee_navigate` in the gateway's Python bridge, where it belongs — the
    /// typed, approval-gated path for opening an application or a URL. So it has
    /// no `ExecutorBackedTool` entry, and `registered_executor_availability`
    /// concluded "no registered executor" and marked it unavailable.
    ///
    /// That conclusion is wrong in the way that matters: the tool works, she
    /// calls it, and it is how every URL gets opened. But it made the tool
    /// registry permanently `Degraded` — "TOOL REGISTRY: DEGRADED", "47/48
    /// READY" on the owner's own screen — which is a health surface reporting a
    /// fault that does not exist. A dashboard that is always slightly red is a
    /// dashboard nobody reads when something is genuinely wrong.
    ///
    /// It stays out of the conversational manifest, which is correct: that
    /// manifest is the list the RUST bridge can execute, and this one would fail
    /// there. Hermes registers it separately, under its own toolset.
    pub fn executed_by_hermes_child(tool_id: &str) -> bool {
        tool_id == "eevee.desktop.navigate"
    }

    pub const fn route(self) -> ToolExecutorRoute {
        match self {
            Self::BriefingPresent => ToolExecutorRoute::BriefingNavigation,
            Self::PresentationShowSurface | Self::PresentationCompose => {
                ToolExecutorRoute::Presentation
            }
            // Their own route, for the reason presentation has one: the pipeline
            // runs Hermes worker agents and a CLI, neither of which finishes
            // inside the goal-tool executor.
            Self::RankforgeProduceDraft
            | Self::RankforgePublish
            | Self::RankforgeChannelReport
            | Self::RankforgeCrewStatus
            | Self::RankforgeChannelStatus
            | Self::EngineerInvestigate
            | Self::RankforgeCancelRun
            | Self::AgentFindSpecialists
            | Self::AgentDispatch
            | Self::AgentJobs
            | Self::AgentCancel
            | Self::ProjectCreate
            | Self::SkillPromoteVerifiedWorkflow
            | Self::MarketingCreateCampaignDraft
            // Moved off the goal-tool path deliberately.
            //
            // The owner asked "why can't eevee see the pipelines for the
            // hermes agents and their runtimes to see if it's operational".
            // Answering that honestly means *running* something, not reading a
            // field: the goal-tool executor could only return three status
            // strings it was handed, which reports that the runtime believes it
            // is fine — the one claim a broken runtime would also make.
            //
            // On this route the arm has the `AppHandle`, so the question is
            // answered by delegating a real verified execution end to end.
            | Self::RuntimeInspect
            // Shells out to a player, so it finishes outside the goal-tool
            // executor for the same reason presentation does.
            | Self::MediaControl => ToolExecutorRoute::ContentPipeline,
            Self::OwnerText
            | Self::OwnerSetLocation
            | Self::OwnerInterject
            | Self::WebReadPage
            | Self::CodeRun
            | Self::ApplicationOpen
            | Self::GoalWriteArtifact
            | Self::WorkspaceReadFile
            | Self::HermesConnectivity
            | Self::CurrentInformationLookup
            | Self::MemoryRecall
            | Self::WeatherForecast
            | Self::PlacesSearch
            | Self::MachineReadFile
            | Self::MachineSearchFiles
            | Self::MachineListDirectory
            | Self::MachineListProcesses
            | Self::MachineMemoryPressure
            | Self::MachineGitHistory
            | Self::MachineCurrentActivity
            | Self::MachineActivitySummary
            | Self::MachineLookAtScreen
            | Self::MachineInspectUi
            | Self::MachineUiAction
            | Self::MachineDriveApp
            | Self::MachineComputerSession
            | Self::InboxTriage
            | Self::VoiceLearnMine
            | Self::CareStatus
            | Self::CareNudge
            | Self::CareLogIntake
            | Self::ReminderSet
            | Self::ReminderList
            | Self::ReminderCancel
            | Self::CalendarAgenda
            | Self::CalendarCreateEvent
            | Self::CalendarDeleteEvent
            | Self::MachineWriteFile
            | Self::MachineRunShell
            | Self::MachineTerminateProcess
            | Self::MachineGitCommit
            | Self::MachineGitPush => ToolExecutorRoute::GoalTools,
        }
    }
}

/// The one reason a built-in tool is unavailable: nothing can run it yet.
///
/// Public because the tests that enforce the invariant assert on it, and a
/// magic string copied into a test is one more thing that can drift.
pub const NO_REGISTERED_EXECUTOR_REASON: &str =
    "not yet migrated to the Phase 3 registered executor";

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_listed_tool_round_trips_through_its_id() {
        let ids = ExecutorBackedTool::ALL
            .into_iter()
            .map(ExecutorBackedTool::tool_id)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            ids.len(),
            ExecutorBackedTool::ALL.len(),
            "two executor-backed tools share one id"
        );
        for tool in ExecutorBackedTool::ALL {
            assert_eq!(ExecutorBackedTool::from_tool_id(tool.tool_id()), Some(tool));
        }
    }

    #[test]
    fn an_unknown_id_has_no_executor() {
        for id in [
            // `eevee.presentation.show_surface` used to be here. It has an
            // executor now — see `presentation_bridge`.
            //
            // `eevee.rankforge.publish` was also here, and no longer is: it
            // gained an executor when the content crew was reconnected. It stays
            // out of the owner's reach by a different and better mechanism —
            // `ApprovalRequirement::Always`, which the conversational filter
            // enforces — rather than by having no way to run at all.
            "eevee.desktop.navigate",
            "",
            "eevee.runtime.inspect.v2",
            "eevee.machine.exec",
        ] {
            assert_eq!(ExecutorBackedTool::from_tool_id(id), None, "{id}");
        }
    }

    /// The machine-access surface, named by id.
    ///
    /// A list rather than a predicate over the id, and the list is the point:
    /// membership is what applies the kill switch and the append-only record,
    /// so a variant that joins the surface — or quietly leaves it — has to be a
    /// deliberate edit to something the owner can read.
    ///
    /// This deliberately no longer matches on the `eevee.machine.` prefix. The
    /// self-care tools are about the owner rather than about his machine and
    /// are named accordingly, but they read the same standing watch, so they
    /// sit inside the same switch and the same log. Tying the surface to a name
    /// would have forced the choice between an honest name and an audited tool.
    #[test]
    fn the_machine_access_surface_is_named_and_covers_everything_that_watches() {
        let tier = ExecutorBackedTool::ALL
            .into_iter()
            .filter(|tool| tool.is_machine_access())
            .map(ExecutorBackedTool::tool_id)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            tier,
            BTreeSet::from([
                "eevee.care.log_intake",
                "eevee.care.nudge",
                "eevee.care.status",
                "eevee.machine.activity_summary",
                "eevee.machine.current_activity",
                "eevee.machine.git_commit",
                "eevee.machine.git_history",
                "eevee.machine.git_push",
                // The strongest member, and the reason the list is worth
                // reading: this one reads the contents of his screen.
                "eevee.machine.look_at_screen",
                // Role/label inspection reads less than pixels, while the
                // action posts one event; both still require the same kill
                // switch and append-only record.
                "eevee.machine.inspect_ui",
                "eevee.machine.ui_action",
                // The widest member: a session driving one app with events
                // addressed to its process, the owner's own cursor untouched.
                "eevee.machine.drive_app",
                // Browser work is isolated from the owner's cursor and Chrome,
                // but still reaches external accounts and therefore answers to
                // the same kill switch and append-only audit.
                "eevee.machine.computer_session",
                // The other one worth reading the list for: his correspondence.
                "eevee.inbox.triage",
                "eevee.machine.list_directory",
                "eevee.machine.list_processes",
                "eevee.machine.memory_pressure",
                "eevee.machine.read_file",
                "eevee.machine.run_shell",
                "eevee.machine.search_files",
                "eevee.machine.terminate_process",
                "eevee.machine.write_file",
                // Writes a file derived from his microphone, so it answers
                // to the same "stop reaching into my machine" switch.
                "eevee.voice.learn_mine",
            ])
        );
        // The half that still is a rule rather than a list: everything named
        // `eevee.machine.` is in the surface, without exception.
        for tool in ExecutorBackedTool::ALL {
            assert!(
                !tool.tool_id().starts_with("eevee.machine.") || tool.is_machine_access(),
                "{} touches the machine without being audited or killable",
                tool.tool_id()
            );
        }
    }

    /// Self-care changes durable state about the owner and still needs no
    /// approval, which is only defensible because it changes nothing on the
    /// machine. Asserted so that a later edit cannot slide a real mutation in
    /// beside "he had lunch" and inherit the ungated path.
    #[test]
    fn the_self_care_tools_are_audited_but_are_not_mutations() {
        for tool in [
            ExecutorBackedTool::CareStatus,
            ExecutorBackedTool::CareNudge,
            ExecutorBackedTool::CareLogIntake,
        ] {
            assert!(tool.is_machine_access(), "{}", tool.tool_id());
            assert!(!tool.is_machine_mutation(), "{}", tool.tool_id());
            assert!(tool.tool_id().starts_with("eevee.care."));
        }
    }

    /// The two tiers, and the fact that they do not overlap.
    ///
    /// The distinction decides whether an invocation may run without an owner
    /// approval bound to it, so a mutation that fell out of this set would be
    /// an ungated mutation. Asserted by name rather than by predicate so that
    /// adding a variant to the mutation half is a deliberate edit to a list the
    /// owner can read, not a `matches!` arm someone widened.
    #[test]
    fn the_mutation_tier_is_named_and_is_inside_the_access_surface() {
        let mutations = ExecutorBackedTool::ALL
            .into_iter()
            .filter(|tool| tool.is_machine_mutation())
            .map(ExecutorBackedTool::tool_id)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            mutations,
            BTreeSet::from([
                "eevee.machine.git_commit",
                "eevee.machine.git_push",
                "eevee.machine.run_shell",
                "eevee.machine.terminate_process",
                "eevee.machine.write_file",
            ])
        );
        for tool in ExecutorBackedTool::ALL {
            assert!(
                !tool.is_machine_mutation() || tool.is_machine_access(),
                "{} mutates without being audited or killable",
                tool.tool_id()
            );
        }
        // Commit and push are separate identities, not one tool with a flag.
        // Push is the consequential half — it publishes to somewhere Eevee
        // cannot take it back from — and must carry its own approval.
        assert_ne!(
            ExecutorBackedTool::MachineGitCommit,
            ExecutorBackedTool::MachineGitPush
        );
    }
}
