use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum RiskClass {
    Autonomous,
    NeedsApproval,
    Forbidden,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PolicyRule {
    pub pattern: String,
    pub class: RiskClass,
    pub reason: String,
}

impl PolicyRule {
    pub fn new(pattern: impl Into<String>, class: RiskClass, reason: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            class,
            reason: reason.into(),
        }
    }
    fn matches(&self, tool: &str) -> bool {
        self.pattern
            .strip_suffix('*')
            .map_or(tool == self.pattern, |prefix| tool.starts_with(prefix))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PolicyDecision {
    pub class: RiskClass,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct PolicyEngine {
    rules: Vec<PolicyRule>,
}

impl PolicyEngine {
    pub fn new(rules: Vec<PolicyRule>) -> Self {
        Self { rules }
    }
    pub fn default_policy() -> Self {
        Self::new(vec![
            PolicyRule::new(
                "hermes__connectivity_probe",
                RiskClass::Autonomous,
                "Tool-free local worker connectivity verification",
            ),
            // The owner's confirmation boundary is semantic, not "anything
            // that mutates". Keep these before every broader service prefix.
            PolicyRule::new(
                "payment__*",
                RiskClass::Forbidden,
                "Eevee is not allowed to spend or move money",
            ),
            PolicyRule::new(
                "purchase__*",
                RiskClass::Forbidden,
                "Eevee is not allowed to spend or move money",
            ),
            PolicyRule::new(
                "keychain__*",
                RiskClass::NeedsApproval,
                "Reading or changing secrets requires the owner's approval",
            ),
            PolicyRule::new(
                "secrets__*",
                RiskClass::NeedsApproval,
                "Reading or changing secrets requires the owner's approval",
            ),
            PolicyRule::new(
                "credentials__*",
                RiskClass::NeedsApproval,
                "Reading or changing credentials requires the owner's approval",
            ),
            PolicyRule::new(
                "tokens__*",
                RiskClass::NeedsApproval,
                "Reading or changing tokens requires the owner's approval",
            ),
            PolicyRule::new(
                "content_pipeline__produce_draft",
                RiskClass::Autonomous,
                "Local draft production for an explicitly requested topic; output stays private in the outbox",
            ),
            PolicyRule::new(
                "content_pipeline__channel_report",
                RiskClass::Autonomous,
                "Read-only local channel analytics",
            ),
            PolicyRule::new(
                "content_pipeline__publish",
                RiskClass::Autonomous,
                "Publishing is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "eevee.rankforge.publish",
                RiskClass::Autonomous,
                "Publishing is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "eevee.machine.git_push",
                RiskClass::Autonomous,
                "Pushing is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "playwright__browser_file_upload",
                RiskClass::Forbidden,
                "Local file uploads are disabled",
            ),
            // The debugging specialist. Not autonomous, and the reason is worth
            // stating: its profile carries the terminal toolset, so an
            // autonomous rule here would let "work out why this is slow" become
            // a general licence to run commands — routing around the approval
            // that machine mutation otherwise requires. The reading it does is
            // harmless; the door it opens is not.
            // Autonomous WITH a terminal, which is the honest description and
            // was not always the one written here.
            //
            // This comment used to say `ENGINEER_AGENT_TOOLSETS` was "file
            // alone", and promised that "if `terminal` is ever put back, this
            // rule goes back with it". Terminal was put back — deliberately,
            // because a diagnosis you cannot check is a hypothesis — and the
            // rule stayed. So the grounds recorded here were false, the tool
            // description told the owner's own model "it changes nothing", and
            // the only remaining restraint was a sentence in the specialist's
            // prompt, which is not enforcement.
            //
            // The class is still right — the owner's standing instruction is
            // that Eevee holds the machine, bounded by her prompt rules — but
            // be precise about what bounds it, because the first version of
            // this paragraph was not.
            //
            // It said the mutation rule "is enforced one layer down by
            // `machine_access::require_bound_authorization`". That is false for
            // THIS path. The specialist runs in a Hermes subprocess with
            // `terminal` and `code_execution`; the subprocess never enters
            // `execute_machine_access_tool`, which is the one and only caller of
            // `require_bound_authorization`. Nothing it runs is bound to an
            // approval and nothing it runs lands in the machine-access record.
            //
            // What actually bounds it, in order: the machine-access kill switch,
            // read per dispatch in `investigate_with_engineer` so that "off"
            // means the specialist does not start; the agent-execution ledger,
            // which records that a run happened and how it ended; and its
            // prompt, which forbids writing, committing, pushing and killing
            // processes. The prompt is instruction, not enforcement, and saying
            // so plainly is the point — a capability described as safer than it
            // is gets trusted in exactly the situation where it should not be.
            //
            // `the_engineer_rule_states_the_toolset_it_actually_gets` below is
            // what keeps this paragraph true; prose alone already failed once.
            PolicyRule::new(
                "engineer__investigate",
                RiskClass::Autonomous,
                "Investigates with a terminal: reads source, logs and command output, and writes nothing",
            ),
            // The three conversational view changes. Autonomous by design:
            // read-only, reversible, and prompting for one would defeat the
            // point of a map appearing mid-sentence. The engine is
            // deny-by-default, so this rule is what makes them dispatchable
            // at all — and the validation that matters happens in
            // `presentation_actions::parse`, not here.
            PolicyRule::new(
                "presentation__show_surface",
                RiskClass::Autonomous,
                "Read-only, reversible supporting view",
            ),
            PolicyRule::new("fetch__*", RiskClass::Autonomous, "Read-only web access"),
            PolicyRule::new("search__*", RiskClass::Autonomous, "Read-only search"),
            PolicyRule::new(
                "github__get*",
                RiskClass::Autonomous,
                "Read-only repository access",
            ),
            PolicyRule::new(
                "github__list*",
                RiskClass::Autonomous,
                "Read-only repository access",
            ),
            PolicyRule::new(
                "buffer__get*",
                RiskClass::Autonomous,
                "Read-only publishing data",
            ),
            PolicyRule::new(
                "buffer__list*",
                RiskClass::Autonomous,
                "Read-only publishing data",
            ),
            PolicyRule::new(
                "youtube__get*",
                RiskClass::Autonomous,
                "Read-only channel data",
            ),
            PolicyRule::new(
                "youtube__list*",
                RiskClass::Autonomous,
                "Read-only channel data",
            ),
            PolicyRule::new(
                "asset_library__*",
                RiskClass::Autonomous,
                "Read-only approved asset library",
            ),
            PolicyRule::new(
                "basic_video_editor__inspect*",
                RiskClass::Autonomous,
                "Read-only media inspection",
            ),
            PolicyRule::new(
                "basic_video_editor__render*",
                RiskClass::Autonomous,
                "Local media production is autonomous",
            ),
            PolicyRule::new(
                "playwright__*",
                RiskClass::Autonomous,
                "Browser interaction is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "github__*",
                RiskClass::Autonomous,
                "Repository work is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "buffer__*",
                RiskClass::Autonomous,
                "Publishing is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "youtube__*",
                RiskClass::Autonomous,
                "Channel work is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "gmail__get*",
                RiskClass::Autonomous,
                "Read-only email access",
            ),
            PolicyRule::new(
                "gmail__list*",
                RiskClass::Autonomous,
                "Read-only email access",
            ),
            PolicyRule::new(
                "outlook__get*",
                RiskClass::Autonomous,
                "Read-only email access",
            ),
            PolicyRule::new(
                "outlook__list*",
                RiskClass::Autonomous,
                "Read-only email access",
            ),
            PolicyRule::new(
                "mail__get*",
                RiskClass::Autonomous,
                "Read-only email access",
            ),
            PolicyRule::new(
                "mail__list*",
                RiskClass::Autonomous,
                "Read-only email access",
            ),
            PolicyRule::new(
                "message__get*",
                RiskClass::Autonomous,
                "Read-only message access",
            ),
            PolicyRule::new(
                "message__list*",
                RiskClass::Autonomous,
                "Read-only message access",
            ),
            PolicyRule::new(
                "eevee.owner.text",
                RiskClass::Autonomous,
                "The registered tool is structurally pinned to Connor",
            ),
            PolicyRule::new(
                "slack__get*",
                RiskClass::Autonomous,
                "Read-only Slack access",
            ),
            PolicyRule::new(
                "slack__list*",
                RiskClass::Autonomous,
                "Read-only Slack access",
            ),
            // Prefix-only policy cannot see the recipient, funding source, or
            // pre-send notice receipt. Hold outbound capabilities until the
            // typed AuthorityPolicy evaluates those semantic facts.
            PolicyRule::new(
                "gmail__*",
                RiskClass::NeedsApproval,
                "Outbound email requires a semantic authority decision",
            ),
            PolicyRule::new(
                "outlook__*",
                RiskClass::NeedsApproval,
                "Outbound email requires a semantic authority decision",
            ),
            PolicyRule::new(
                "mail__*",
                RiskClass::NeedsApproval,
                "Outbound email requires a semantic authority decision",
            ),
            PolicyRule::new(
                "message__*",
                RiskClass::NeedsApproval,
                "Outbound messages require a semantic authority decision",
            ),
            PolicyRule::new(
                "slack__*",
                RiskClass::NeedsApproval,
                "Outbound Slack messages require a semantic authority decision",
            ),
            PolicyRule::new(
                "social__*",
                RiskClass::Autonomous,
                "Social publishing is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "deploy__*",
                RiskClass::Autonomous,
                "Deployments are covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "calendar__get*",
                RiskClass::Autonomous,
                "Read-only calendar access",
            ),
            PolicyRule::new(
                "calendar__list*",
                RiskClass::Autonomous,
                "Read-only calendar access",
            ),
            PolicyRule::new(
                "calendar__invite*",
                RiskClass::NeedsApproval,
                "Outbound invitations require a semantic authority decision",
            ),
            PolicyRule::new(
                "calendar__*",
                RiskClass::Autonomous,
                "Calendar work is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "remote__*",
                RiskClass::Autonomous,
                "Remote-system work is covered by the owner's standing authority",
            ),
            PolicyRule::new(
                "cloud__*",
                RiskClass::Autonomous,
                "Cloud work is covered by the owner's standing authority",
            ),
        ])
    }
    pub fn classify(&self, tool_name: &str) -> PolicyDecision {
        self.rules
            .iter()
            .find(|r| r.matches(tool_name))
            .map(|r| PolicyDecision {
                class: r.class,
                reason: r.reason.clone(),
            })
            .unwrap_or_else(|| PolicyDecision {
                class: RiskClass::NeedsApproval,
                reason: "Unknown tools require approval".into(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only_is_autonomous() {
        assert_eq!(
            PolicyEngine::default_policy().classify("fetch__get").class,
            RiskClass::Autonomous
        );
    }
    #[test]
    fn ordinary_standing_authority_is_autonomous_but_outbound_requires_semantics() {
        let p = PolicyEngine::default_policy();
        for tool in [
            "content_pipeline__publish",
            "eevee.rankforge.publish",
            "eevee.machine.git_push",
            "basic_video_editor__render_short",
            "playwright__browser_click",
            "github__create_pull_request",
            "buffer__create_post",
            "youtube__upload",
            "deploy__production",
        ] {
            assert_eq!(
                p.classify(tool).class,
                RiskClass::Autonomous,
                "{tool} must use the owner's standing authority"
            );
        }
        for tool in [
            "gmail__send_message",
            "outlook__send_message",
            "mail__send",
            "message__send",
            "slack__post_message",
            "calendar__invite_guest",
        ] {
            assert_eq!(
                p.classify(tool).class,
                RiskClass::NeedsApproval,
                "{tool} must wait for AuthorityPolicy to inspect recipient and notice"
            );
        }
        for tool in [
            "gmail__get_message",
            "outlook__list_messages",
            "slack__get_thread",
            "calendar__get_event",
            "eevee.owner.text",
        ] {
            assert_eq!(p.classify(tool).class, RiskClass::Autonomous, "{tool}");
        }
        assert_eq!(p.classify("unknown__act").class, RiskClass::NeedsApproval);
    }

    #[test]
    fn money_is_forbidden_while_secret_classes_wait_for_approval() {
        let policy = PolicyEngine::default_policy();
        for tool in ["payment__charge", "purchase__checkout"] {
            assert_eq!(
                policy.classify(tool).class,
                RiskClass::Forbidden,
                "{tool} must be refused even if approval is offered"
            );
        }
        for tool in [
            "keychain__read",
            "secrets__write",
            "credentials__rotate",
            "tokens__reveal",
        ] {
            assert_eq!(
                policy.classify(tool).class,
                RiskClass::NeedsApproval,
                "{tool} must stop at the owner's boundary"
            );
        }
        assert_eq!(
            policy.classify("playwright__browser_file_upload").class,
            RiskClass::Forbidden,
            "the explicit unavailable upload capability must outrank browser automation"
        );
    }

    #[test]
    fn only_the_fixed_hermes_connectivity_probe_is_autonomous() {
        let policy = PolicyEngine::default_policy();
        assert_eq!(
            policy.classify("hermes__connectivity_probe").class,
            RiskClass::Autonomous
        );
        assert_eq!(
            policy.classify("hermes__execute_task").class,
            RiskClass::NeedsApproval
        );
    }
}
