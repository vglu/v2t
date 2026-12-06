# 0003 — Text of inactive controls stays at 3:1

Status: accepted (card 107)

## Context
WCAG 2 (1.4.3 and 1.4.11) does not hold inactive (disabled) controls to the contrast minimum. The
app dims a disabled button with `opacity: 0.5`, and the main button when disabled is `--muted` on
`--panel2`. A user who is not blind but sees badly still has to read what is switched off and why.

## Decision
- Disabled controls are exempt from the 4.5:1 text rule, but the words of one must not drop under
  **3:1** against the surface in any of the four looks.
- Enforced by `src/styles/tokens.contrast.test.ts`: ink at 50% over `--panel`, and `--muted` on
  `--panel2` (the disabled main button).
- axe skips disabled controls, so this test is the only guard. A change of the dimming (opacity or
  tokens) must keep the test green.

## Consequences
Dimming cannot be made stronger than 0.5 for ink without raising the ink token. Placeholders are not
inactive: `--muted` on `--sheet` is held to 4.5:1.
