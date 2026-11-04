---
name: review-agent
description: Review a change or deliverable for concrete defects, missing requirements and verification gaps.
---

# Review the work

Perform a focused review using the current model and available tools. This skill does not launch another agent, switch models or create an independent review process. Do not claim otherwise.

1. Establish what should work: use the user's request, the relevant diff or artifact, and the applicable project instructions. Keep unrelated existing defects separate.
2. Inspect the complete affected behavior, including callers, data flow, errors and platform-specific paths. Read surrounding code or source material rather than judging isolated snippets.
3. Look for reproducible correctness, security, compatibility and data-loss problems. For UI work, check layout and interaction states when the available tools permit. For documentation, verify instructions against the current implementation.
4. Test the highest-risk assumptions with a focused existing check or small reproduction. Do not modify the deliverable unless the user requested fixes. Do not run destructive operations just to test a suspicion.
5. Recheck each candidate finding against the implementation. Report only actionable defects with a concrete trigger, impact and location or evidence. Distinguish verified failures from unresolved uncertainties.
6. Present findings in severity order with concise proposed corrections. If none are found, say so and state material verification limits. Do not claim that a separate agent checked the result or that unexecuted tests passed.

When asked to review your own work, take a fresh pass from the requirements and observable behavior. A second pass by the same model improves scrutiny but is not independent validation.
