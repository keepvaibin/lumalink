# LumaScript doc samples: compile gate report

Written by `tools/doc_check/check_mod_docs.py`. Paths are relative to `docs/modding`. A line is the line in the page, so `path:line` can be opened as it is.

Docs read at commit dee1dc0b9.

## Summary

| | Count |
|---|---|
| Pages scanned | 158 |
| `lumascript` blocks found | 613 |
| Compiled clean | 558 |
| Broken | 0 |
| Needs its mod | 17 |
| Excerpts of a LumaKit module | 37 |
| Expected errors, shown | 1 |
| Skipped | 0 |
| Sample files (`sample file:` blocks) | 3, with errors 0 |
| Relative links checked | 1070 |
| Dead links | 0 |
| Example mods built | 14, with errors 0 |

Blocks by how they were compiled (a block cut at `...` lines can count in two): fragment 6, module 166, signature 443.

## Audit rows

### M-016: docs wrong: events.md links docs/modding/EVENTS.md, which does not exist

What is checked: the link check: dead relative links and anchors in every page. Findings: **0**.

The checker finds nothing for this row.


### M-115: docs wrong: detailed-rules.md tells modders to write `if let p = MarioAccess::getPlayerActor { ... }`, which the compiler refuses

What is checked: S0083 (a call written without `()`) in the blocks of reference/lumascript/detailed-rules.md, and the same form in inline code of reference/lumascript pages (a text check). Findings: **0**.

The checker finds nothing for this row.


### M-120: docs wrong: the reference writes calls without `()` and uses `vec3` alone as a zero vector; the compiler refuses both

What is checked: S0083 and S0053 (a call written without `()`, `vec3` alone as a value) in the blocks of reference/lumascript, and the same forms in inline code (a text check). M-115 is a subset of it. Findings: **0**.

The checker finds nothing for this row.


### M-170: docs wrong: code blocks the compiler refuses

What is checked: S0083 in the blocks of the four pages the row names (functions-structs-and-enums, hooks, values-and-memory, tasks). Findings: **0**.

The checker finds nothing for this row.


### M-171: docs wrong: features documented as working that the compiler refuses with S0800

What is checked: S0800 (not built yet) in any block. A block that has an earlier error never reaches the code phase, so S0800 shows only in a block whose other errors are fixed. Findings: **0**.

The checker finds nothing for this row.


### M-176: docs wrong: three service pages tell C modders to import an older version than the header provides

What is checked: a text check, not a compile: the version a service page gives against its header's MAJOR and MINOR. Findings: **0**.

The checker finds nothing for this row.


### M-177: docs wrong (low): anim.md's limits table gives three limits one description

What is checked: a text check, not a compile: a limits-table row with no description. A compile cannot see this row. Findings: **0**.

The checker finds nothing for this row.


### N-2015: E-mod-docs (be84dd18e): draw-view.md has draw.view 1.2, main_rig, LumaDrawViewLook, LUMA_DRAW_VIEW_AHEAD_MOST and main_cut; fs.md LUMA_FS_WRITES_HELD_MOST; input.md 1.4 (look_mode, look, LumaInputLook), player.md 1.1 (set_drawn, its parts); the hand-written pages name their event enums. Against main's headers every type, constant and function is named on its page but the service tables' own names (LumaXService, LUMA_X_NAME); tools/doc_check/check_mod_docs.py of LumaLink f9d8069 (phase3/lumalink-ready) row N-2015: 0 (at 9f309c16c: 7)

What is checked: a text check, not a compile: a constant, type or function of the service's header or forms that its page never says (the row names draw.view 1.1: `main_rig`, `LumaDrawViewLook`, `LUMA_DRAW_VIEW_AHEAD_MOST`). Findings: **0**.

The checker finds nothing for this row.


## Dead links

None.


## Broken blocks

Each line is the error's own line in the page; the block opens at the fence line given.

None.


### Sample files

Errors of the files the pages give their sample mods (C, headers), on the line in the page.

None.


## Excerpts of a LumaKit module

Blocks of a LumaKit page that show declarations of its module. Each text is a run of lines of the module's source, which LumaKit's own build compiles, so it is not compiled alone (alone it names the module's other declarations).

- `reference/lumakit/actor.md:100` is in `source/actor.lum` (S0049 alone)
- `reference/lumakit/actor.md:121` is in `source/actor.lum` (S0049 alone)
- `reference/lumakit/area.md:52` is in `source/area.lum` (S0049 alone)
- `reference/lumakit/camera.md:47` is in `source/camera.lum` (S0049 alone)
- `reference/lumakit/gravity.md:48` is in `source/gravity.lum` (S0049 alone)
- `reference/lumakit/gravity.md:64` is in `source/gravity.lum` (S0049 alone)
- `reference/lumakit/hud.md:58` is in `source/hud.lum` (S0049 alone)
- `reference/lumakit/hud.md:71` is in `source/hud.lum` (S0049 alone)
- `reference/lumakit/hud.md:82` is in `source/hud.lum` (S0049 alone)
- `reference/lumakit/hud.md:94` is in `source/hud.lum` (S0049 alone)
- `reference/lumakit/item.md:81` is in `source/item.lum` (S0049 alone)
- `reference/lumakit/menu.md:38` is in `source/menu.lum` (S0049 alone)
- `reference/lumakit/net-kit.md:53` is in `source/net/kit.lum` (S0049 alone)
- `reference/lumakit/net-kit.md:73` is in `source/net/kit.lum` (S0049 alone)
- `reference/lumakit/owned.md:33` is in `source/owned.lum` (S0047 alone)
- `reference/lumakit/player-character.md:45` is in `source/player/character.lum` (S0034 alone)
- `reference/lumakit/player-character.md:60` is in `source/player/character.lum` (S0049 alone)
- `reference/lumakit/player-character.md:80` is in `source/player/character.lum` (S0049 alone)
- `reference/lumakit/player-form.md:58` is in `source/player/form.lum` (S0034 alone)
- `reference/lumakit/player-form.md:85` is in `source/player/form.lum` (S0049 alone)
- `reference/lumakit/player-state.md:53` is in `source/player/state.lum` (S0800 alone)
- `reference/lumakit/player-state.md:112` is in `source/player/state.lum` (S0049 alone)
- `reference/lumakit/player-state.md:124` is in `source/player/state.lum` (S0049 alone)
- `reference/lumakit/pointer.md:69` is in `source/pointer.lum` (S0049 alone)
- `reference/lumakit/progress.md:54` is in `source/progress.lum` (S0049 alone)
- `reference/lumakit/progress.md:64` is in `source/progress.lum` (S0049 alone)
- `reference/lumakit/projectile.md:36` is in `source/projectile.lum` (S0800 alone)
- `reference/lumakit/replay.md:71` is in `source/replay.lum` (S0049 alone)
- `reference/lumakit/replay.md:83` is in `source/replay.lum` (S0049 alone)
- `reference/lumakit/replay.md:93` is in `source/replay.lum` (S0049 alone)
- `reference/lumakit/replay.md:106` is in `source/replay.lum` (S0049 alone)
- `reference/lumakit/ride.md:38` is in `source/ride.lum` (S0034 alone)
- `reference/lumakit/ride.md:56` is in `source/ride.lum` (S0049 alone)
- `reference/lumakit/screen.md:42` is in `source/screen.lum` (S0049 alone)
- `reference/lumakit/stage.md:95` is in `source/stage.lum` (S0049 alone)
- `reference/lumakit/stage.md:224` is in `source/stage.lum` (S0049 alone)
- `reference/lumakit/ui-kit.md:62` is in `source/ui/kit.lum` (S0049 alone)

## Expected errors, shown

Blocks marked `<!-- sample: S0075 -->`: a mistake the page shows on purpose. Each passes because the compiler gives the marked code and no other error.

- `reference/lumascript/text-and-service-values.md:43` S0075

## Needs its mod

Blocks whose only errors are about something the sample leaves to its mod or to another block. The reason is the compiler's own code. Where `docs/modding/examples/<page name>` exists it was built whole (see Example mods).

- 7 blocks, S0047: a name the sample does not declare (another block, or the mod's own)
- 7 blocks, S0040: an option the mod's luma.json declares
- 4 blocks, S0136: content the mod's own files give (a model, sound, text or movie)
- 2 blocks, S0079: a `self` of a class or struct the sample does not declare
- 1 blocks, S0032: a C header of the mod
- 1 blocks, S0072: a `return` of a fragment: the result type of its function is not in the block
- 1 blocks, S0042: a class the mod declares elsewhere

- `how-tos/testing-a-mod.md:88` S0047
- `how-tos/writing-code-in-c.md:50` S0032
- `reference/lumascript/lifecycle.md:12` S0040
- `reference/lumascript/state-machines.md:12` S0042, S0047, S0079, S0136
- `reference/lumascript/statements-and-expressions.md:12` S0047, S0072
- `reference/lumascript/tasks.md:12` S0047, S0079
- `reference/lumascript/tests.md:12` S0047
- `reference/lumascript/values-and-memory.md:24` S0047
- `reference/test-files.md:223` S0047
- `tutorials/a-new-galaxy.md:83` S0136 (example mod built clean)
- `tutorials/a-new-power-up.md:161` S0040, S0136 (example mod built clean)
- `tutorials/a-video-in-a-galaxy.md:129` S0136 (example mod built clean)
- `tutorials/balloon-world.md:77` S0040 (example mod built clean)
- `tutorials/hide-the-hud.md:41` S0040 (example mod built clean)
- `tutorials/livesplit-link.md:54` S0040 (example mod built clean)
- `tutorials/livesplit-link.md:229` S0040 (example mod built clean)
- `tutorials/online-leaderboard.md:90` S0040 (example mod built clean)

## Example mods

- `examples/a-new-galaxy`: built clean
- `examples/a-new-npc`: built clean
- `examples/a-new-power-up`: built clean
- `examples/a-small-tweak`: built clean
- `examples/a-video-in-a-galaxy`: built clean
- `examples/balloon-world`: built clean
- `examples/balloon-world/tests/server`: built clean
- `examples/first-mod`: built clean
- `examples/ghost-time-trial`: built clean
- `examples/hide-the-hud`: built clean
- `examples/livesplit-link`: built clean
- `examples/livesplit-link/tests/run/server`: built clean
- `examples/online-leaderboard`: built clean
- `examples/online-leaderboard/tests/board/server`: built clean

## Skipped

None.


Runtime 58 s, 26 builds.
