# Combat preferences

Open **Preferences › World and rendering › Combat**. The Combat page contains target-coloured crosshairs, hitmarkers, fading damage reports, the kill feed, rez queue warnings, the shoulder camera, and aim-down-sights. The regular crosshair shape, colour, and size are under **Camera › Mouselook**.

The shoulder camera is an optional desktop mouselook view. Signed shoulder offset chooses the side, and distance and height adjust framing. The desktop view converges with the normal mouselook aim ray at 30 metres. Close targets may show parallax between the reticle and the weapon. Scripted controls and the simulator's aim origin stay on the unshifted mouselook view.

With aim-down-sights enabled, hold the right mouse button in mouselook to zoom. Aiming field of view, mouse sensitivity multiplier, and transition time are configurable. Setting the transition to zero makes zoom immediate.

## Combat2 and the Aurora bridge

Enable **Use the Aurora bridge** under **Preferences › Aurora › Behavior**. Then enable the desired feedback under **World and rendering › Combat**. Aurora installs or upgrades its bridge automatically. The bridge listens to the simulator's [Combat2 log](https://wiki.secondlife.com/wiki/Combat_Log) while hitmarkers, damage reports, or the kill feed are enabled. It delivers selected events privately to the viewer, which uses them for the HUD. If you wore the [standalone diagnostic relay](combat_relay.lsl), detach it after switching to the built-in bridge to avoid counting events twice.

Hitmarkers and damage reports show outgoing scripted damage while aiming in mouselook. The kill feed shows deaths separately. Combat2 events can arrive in simulator batches, so feedback can arrive after the shot. Rez queue warnings follow simulator download and upload queue statistics. They are a regional signal and do not report the completion of an individual scripted rez.

The kill feed has a draggable preview while Combat preferences are open. Its viewport-relative position, alignment, scale, background opacity, display time, entry count, icon display, final damage display and name colors are saved in preferences. Damage icons follow Soapstorm's Combat2 mapping. The bridge includes final damage in a death report when a matching damage event occurs in the same simulator batch.

Under **Avatars › Name tags › Name colors**, enable **Color by faction** and create a local faction name. Assign actual Second Life groups from My groups, Nearby groups or the directory search. The rules use group UUIDs, support multiple groups, and apply to nameplates, map markers and the combat HUD. Individual marks take precedence.

For nearby avatars with a visible group title, the Aurora bridge samples the groups of their public attachments. When the available observations agree, Aurora uses that group ahead of the public profile list. This works independently of whether the group appears in the avatar's profile. Second Life provides no direct active-group UUID for other avatars; the attachment group is an inference, and missing or conflicting observations fall back to public profile memberships. Hidden titles are not queried.

## Offline validation

Set `AURORA_DEMO=1` and `AURORA_DEMO_COMBAT_FEEDBACK=1`, then combine with `AURORA_DEMO_CAMERA=ml`. Capture around frame 642 for the hitmarker, damage report, kill feed, and queue warning. The queue clears at frame 675.

For the shoulder camera use `AURORA_DEMO_CAMERA=ml` with `AURORA_DEMO_COMBAT_CAMERA=shoulder`. For ADS use `AURORA_DEMO_CAMERA=ml-zoom` with `AURORA_DEMO_COMBAT_CAMERA=ads`.

Use `AURORA_DEMO_OPTIONS=avatars:group-colors` to show the group color rules and `AURORA_DEMO_OPTIONS=avatars:group-picker` to open the themed group picker with a sample local faction.

Combat feedback and camera options are Rust implementations inspired by Soapstorm. `SSKF|` is retained for relay interoperability. The LSL example implements the documented Second Life Combat2 log interface.
