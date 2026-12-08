import type {
  SubsystemAvailability,
  SubsystemStatusView,
  SystemStatusView,
} from "./types";

export const SUBSYSTEM_STATE_LABELS: Record<
  SubsystemAvailability["state"],
  string
> = {
  healthy: "Healthy",
  degraded: "Degraded",
  offline: "Offline",
  not_integrated: "Not integrated",
  unknown: "Unreported",
};

/** A healthy subsystem has nothing to explain away. */
export function subsystemReason(
  availability: SubsystemAvailability,
): string | null {
  return availability.state === "healthy" ? null : availability.reason;
}

/**
 * Broken things first, then things nothing has reported, then the gaps, then
 * everything that is fine. The panel should lead with what needs the owner.
 */
const STATE_ORDER: Record<SubsystemAvailability["state"], number> = {
  degraded: 0,
  offline: 0,
  unknown: 1,
  not_integrated: 2,
  healthy: 3,
};

export function orderedSubsystems(
  subsystems: readonly SubsystemStatusView[],
): SubsystemStatusView[] {
  return [...subsystems].sort((left, right) => {
    const rank =
      STATE_ORDER[left.availability.state] -
      STATE_ORDER[right.availability.state];
    return rank !== 0 ? rank : left.name.localeCompare(right.name);
  });
}

export function systemStatusHeadline(status: SystemStatusView): string {
  if (status.attention_count > 0) {
    return `${status.attention_count} need attention`;
  }
  if (status.unknown_count > 0) {
    return `${status.unknown_count} unreported`;
  }
  return `${status.healthy_count} healthy`;
}
