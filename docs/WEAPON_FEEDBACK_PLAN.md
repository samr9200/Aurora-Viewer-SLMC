# Planned weapon accuracy and reload feedback

The Combat crosshair should show the spread of a compatible scripted weapon and show progress during a confirmed reload. Prototype both with one existing weapon after the current combat feature ports.

## Discover support on equip

- Aurora sends a versioned capability request on an agreed script channel when an equipped weapon is detected. The exchange establishes that both sides support the protocol. Check the reply against the active owned attachment and outstanding request.
- A compatible weapon sends a profile on equip and when its fire mode changes. Include base and maximum spread, the effects of horizontal movement and crouching, the existing hold-to-fire buildup and recovery rules, and the nominal reload duration.
- A missing or incompatible response leaves the weapon's normal controls and behavior available, with Aurora's regular crosshair. A standard viewer sends no capability request. Clear the weapon profile on holster, detach, or weapon swap.

## Predict the crosshair locally

- Aurora uses the profile, movement, stance, and trigger timing to animate spread. The weapon calculates the actual spread of each shot.
- Report state changes the viewer cannot reliably infer, such as an interrupted burst, an empty magazine, or a mode change. Ordinary firing needs no per-shot or per-frame spread updates.

## Show confirmed reload progress

- The weapon reports reload start, completion, and cancellation. A start event can override the nominal duration if that reload differs.
- Aurora starts a local crosshair effect or countdown when the weapon confirms reload start. Completion, cancellation, holster, detach, and weapon swaps clear the effect. Firing becomes available when the weapon permits it.
- Keep the existing scripted firing controls and weapon protocol working.

## Validate the prototype

Exercise movement, crouch, burst buildup and recovery, reload completion and interruption, and weapon swaps. Check missing replies and incompatible versions. Confirm that ordinary firing sends no continuous telemetry and that an unsupported viewer receives no spread or reload messages.

## Planned theme and effect color customization

Add an extra theme color control for the secondary color used in effect gradients, alongside the existing accent, background and text colors. Expose any additional gradient colors needed for complete customization, while preserving the existing animation styles.

All Aurora visual effects must follow the configured theme and effect colors. Audit rezzing grids, transitions, glows, pulses and animated gradients for fixed colors that bypass these settings. Include avatar name tags, their text, borders, backgrounds and decorative gradients, and the user's own minimap icon.

The reported red accent and dark gray or black background still leave teal in the rezzing transition and purple and teal in avatar name tags. These are examples to verify during implementation.

- [ ] Provide controls for the secondary effect color and any additional gradient colors.
- [ ] Make every Aurora effect use the selected colors and derived shades.
- [ ] Make avatar name tags and the user's own minimap icon follow the theme colors.
- [ ] Verify all effects with a red accent and dark gray or black background, checking for unintended fixed teal or purple colors.
- [ ] Persist the choices across launches and provide a reset to defaults.

This feature is planned. Content authored by residents retains its own colors.
