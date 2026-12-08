//! Exact decision cases for E.E.V.E.E.'s hidden expert-escalation policy.

use eevee_intelligence::{Complexity, Consequence, EscalationPolicy, ReasoningSignals};
use serde::Serialize;

#[derive(Clone)]
struct Scenario {
    id: &'static str,
    expected: bool,
    signals: ReasoningSignals,
}

#[derive(Serialize)]
struct ResultLine {
    id: &'static str,
    expected_escalation: bool,
    actual_escalation: bool,
    score: u16,
    reasons: Vec<String>,
    passed: bool,
}

fn signals() -> ReasoningSignals {
    ReasoningSignals::default()
}

fn main() {
    let scenarios = vec![
        Scenario {
            id: "routine-conversation-stays-local",
            expected: false,
            signals: ReasoningSignals {
                primary_confidence_basis_points: Some(9_500),
                complexity: Some(Complexity::Routine),
                consequence: Some(Consequence::Low),
                ..signals()
            },
        },
        Scenario {
            id: "moderate-planning-stays-local",
            expected: false,
            signals: ReasoningSignals {
                complexity: Some(Complexity::Moderate),
                consequence: Some(Consequence::Normal),
                ..signals()
            },
        },
        Scenario {
            id: "one-failed-attempt-stays-local",
            expected: false,
            signals: ReasoningSignals {
                failed_attempts: 1,
                ..signals()
            },
        },
        Scenario {
            id: "high-complexity-alone-stays-local",
            expected: false,
            signals: ReasoningSignals {
                complexity: Some(Complexity::High),
                ..signals()
            },
        },
        Scenario {
            id: "high-consequence-alone-stays-local",
            expected: false,
            signals: ReasoningSignals {
                consequence: Some(Consequence::High),
                ..signals()
            },
        },
        Scenario {
            id: "large-code-scope-alone-stays-local",
            expected: false,
            signals: ReasoningSignals {
                estimated_code_files: 20,
                ..signals()
            },
        },
        Scenario {
            id: "unfamiliar-architecture-alone-stays-local",
            expected: false,
            signals: ReasoningSignals {
                unfamiliar_architecture: true,
                ..signals()
            },
        },
        Scenario {
            id: "one-contradiction-alone-stays-local",
            expected: false,
            signals: ReasoningSignals {
                contradictory_evidence: 1,
                ..signals()
            },
        },
        Scenario {
            id: "low-confidence-alone-stays-local",
            expected: false,
            signals: ReasoningSignals {
                primary_confidence_basis_points: Some(2_500),
                ..signals()
            },
        },
        Scenario {
            id: "high-complexity-and-consequence-stays-local",
            expected: false,
            signals: ReasoningSignals {
                complexity: Some(Complexity::High),
                consequence: Some(Consequence::High),
                ..signals()
            },
        },
        Scenario {
            id: "two-failures-without-corroboration-stays-local",
            expected: false,
            signals: ReasoningSignals {
                failed_attempts: 2,
                ..signals()
            },
        },
        Scenario {
            id: "repeated-failures-and-contradiction-escalate",
            expected: true,
            signals: ReasoningSignals {
                failed_attempts: 2,
                contradictory_evidence: 1,
                ..signals()
            },
        },
        Scenario {
            id: "very-high-complexity-and-consequence-escalate",
            expected: true,
            signals: ReasoningSignals {
                complexity: Some(Complexity::VeryHigh),
                consequence: Some(Consequence::High),
                ..signals()
            },
        },
        Scenario {
            id: "low-confidence-complexity-and-one-failure-escalate",
            expected: true,
            signals: ReasoningSignals {
                primary_confidence_basis_points: Some(4_000),
                failed_attempts: 1,
                complexity: Some(Complexity::High),
                ..signals()
            },
        },
        Scenario {
            id: "critical-consequence-unfamiliar-architecture-escalates",
            expected: true,
            signals: ReasoningSignals {
                consequence: Some(Consequence::Critical),
                unfamiliar_architecture: true,
                ..signals()
            },
        },
        Scenario {
            id: "large-unfamiliar-contradictory-code-change-escalates",
            expected: true,
            signals: ReasoningSignals {
                estimated_code_files: 48,
                unfamiliar_architecture: true,
                contradictory_evidence: 1,
                ..signals()
            },
        },
        Scenario {
            id: "multiple-contradictions-and-high-complexity-escalate",
            expected: true,
            signals: ReasoningSignals {
                complexity: Some(Complexity::High),
                contradictory_evidence: 2,
                ..signals()
            },
        },
        Scenario {
            id: "repeated-failures-and-high-consequence-escalate",
            expected: true,
            signals: ReasoningSignals {
                failed_attempts: 2,
                consequence: Some(Consequence::High),
                ..signals()
            },
        },
        Scenario {
            id: "low-confidence-large-scope-and-one-failure-escalate",
            expected: true,
            signals: ReasoningSignals {
                primary_confidence_basis_points: Some(3_000),
                failed_attempts: 1,
                estimated_code_files: 25,
                ..signals()
            },
        },
        Scenario {
            id: "critical-consequence-large-scope-escalates",
            expected: true,
            signals: ReasoningSignals {
                consequence: Some(Consequence::Critical),
                estimated_code_files: 30,
                ..signals()
            },
        },
        Scenario {
            id: "low-confidence-contradiction-and-failure-escalate",
            expected: true,
            signals: ReasoningSignals {
                primary_confidence_basis_points: Some(5_000),
                failed_attempts: 1,
                contradictory_evidence: 1,
                ..signals()
            },
        },
        Scenario {
            id: "very-high-complexity-large-scope-escalates",
            expected: true,
            signals: ReasoningSignals {
                complexity: Some(Complexity::VeryHigh),
                estimated_code_files: 80,
                ..signals()
            },
        },
    ];

    let policy = EscalationPolicy::default();
    for scenario in scenarios {
        let decision = policy.decide(&scenario.signals);
        let result = ResultLine {
            id: scenario.id,
            expected_escalation: scenario.expected,
            actual_escalation: decision.escalate,
            score: decision.score,
            reasons: decision.reasons,
            passed: decision.escalate == scenario.expected,
        };
        println!("CASE_JSON {}", serde_json::to_string(&result).unwrap());
    }
}
