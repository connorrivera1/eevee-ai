//! Print the exact objectives the initiative loop hands the model.
//!
//! # Why this exists
//!
//! The training corpus has to contain the bytes she actually receives. Writing
//! them out by hand is how the corpus ended up with zero rows matching the
//! reactive objective while every unprompted example used a `[runtime] ...`
//! shape the runtime has never emitted — five weeks of training aimed at a
//! prompt that cannot arrive.
//!
//! So the corpus generator reads its prompts from here instead of retyping
//! them. Run:
//!
//! ```text
//! cargo run -p eevee-runtime --example objective_shapes
//! ```
use eevee_runtime::initiative::{Observation, ObservationKind, objective_from};

fn main() {
    let cases: &[(&str, ObservationKind, &str)] = &[
        (
            "STATED_WANT",
            ObservationKind::StatedWant,
            "he said he wanted the Meridian compliance list pulled together before the submission",
        ),
        (
            "PLAN_APPROVED",
            ObservationKind::PlanApproved,
            "he approved today's plan: clear the queue, then the Shopify listing",
        ),
        (
            "STANDING_GOAL",
            ObservationKind::StandingGoal,
            "his standing goals are due a pass",
        ),
    ];
    for (label, kind, detail) in cases {
        let text = objective_from(
            &[Observation {
                kind: *kind,
                detail: (*detail).to_string(),
                noticed_at_unix_ms: 0,
            }],
            0,
        );
        println!("====={label}=====");
        println!("{text}");
    }
}
