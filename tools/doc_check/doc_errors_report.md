# LumaScript doc samples: compile gate report

Written by `tools/doc_check/check_mod_docs.py`. Paths are relative to `docs/modding`. A line is the line in the page, so `path:line` can be opened as it is.

Docs read at commit 4d0ba9e6b.

## Summary

| | Count |
|---|---|
| Pages scanned | 154 |
| `lumascript` blocks found | 598 |
| Compiled clean | 525 |
| Broken | 25 |
| Needs its mod | 15 |
| Excerpts of a LumaKit module | 32 |
| Expected errors, shown | 0 |
| Skipped | 1 |
| Sample files (`sample file:` blocks) | 0, with errors 0 |
| Relative links checked | 1043 |
| Dead links | 0 |
| Example mods built | 14, with errors 0 |

Blocks by how they were compiled (a block cut at `...` lines can count in two): fragment 6, module 161, signature 432, skipped 1.

Errors in broken blocks, by compiler code:

| Code | Errors | First message |
|---|---|---|
| S0049 | 12 | a `Text` where a `Text` goes |
| S0034 | 5 | `content.model.Model` is not a type |
| S0083 | 5 | `vec3` is a function (call it with `( )`), not a value |
| - | 4 | an excerpt of `kit.hud` that is not in LumaKit's source of it |
| S0001 | 4 | found `->`, expected `(` |
| S0800 | 4 | LumaLink cannot build a stream whose events' fields or takes are not written yet yet |
| S0067 | 3 | a `f32?` where a `f32` goes: take its value first with `if let`, `guard let` or `??` |
| S0075 | 2 | this `net.internet.HttpRequest` lacks its field `timeout_ms`, which has no default |
| S0030 | 1 | `Event` is not in the module `svc.draw` |

## Audit rows

### M-016: docs wrong: events.md links docs/modding/EVENTS.md, which does not exist

What is checked: the link check: dead relative links and anchors in every page. Findings: **0**.

The checker finds nothing for this row.


### M-115: docs wrong: detailed-rules.md tells modders to write `if let p = MarioAccess::getPlayerActor { ... }`, which the compiler refuses

What is checked: S0083 (a call written without `()`) in the blocks of reference/lumascript/detailed-rules.md, and the same form in inline code of reference/lumascript pages (a text check). Findings: **3**.

- `reference/lumascript/detailed-rules.md:125` `if let p = MarioAccess::getPlayerActor { ... }`: a game function used as a value, without `()` (S0083)
- `reference/lumascript/detailed-rules.md:324` `if let p = MarioAccess::getPlayerActor { ... }`: a game function used as a value, without `()` (S0083)
- `reference/lumascript/detailed-rules.md:330` `if let p = MarioAccess::getPlayerActor { ... }`: a game function used as a value, without `()` (S0083)

### M-120: docs wrong: the reference writes calls without `()` and uses `vec3` alone as a zero vector; the compiler refuses both

What is checked: S0083 and S0053 (a call written without `()`, `vec3` alone as a value) in the blocks of reference/lumascript, and the same forms in inline code (a text check). M-115 is a subset of it. Findings: **7**.

- `reference/lumascript/functions-structs-and-enums.md:28` S0083 `vec3` is a function (call it with `( )`), not a value
- `reference/lumascript/functions-structs-and-enums.md:33` S0083 `vec3` is a function (call it with `( )`), not a value
- `reference/lumascript/tasks.md:15` S0083 `get` is a function (call it with `( )`), not a value
- `reference/lumascript/tasks.md:17` S0083 `get` is a function (call it with `( )`), not a value
- `reference/lumascript/values-and-memory.md:27` S0083 `vec3` is a function (call it with `( )`), not a value
- `reference/lumascript/detailed-rules.md:321` `MR::getCurrentStageName ?? ""`: a game function used as a value, without `()` (S0083)
- `reference/lumascript/types.md:32` `let v = vec3`: `vec3` alone used as a value (S0083)

### M-170: docs wrong: code blocks the compiler refuses

What is checked: S0083 in the blocks of the four pages the row names (functions-structs-and-enums, hooks, values-and-memory, tasks). Findings: **5**.

- `reference/lumascript/functions-structs-and-enums.md:28` S0083 `vec3` is a function (call it with `( )`), not a value
- `reference/lumascript/functions-structs-and-enums.md:33` S0083 `vec3` is a function (call it with `( )`), not a value
- `reference/lumascript/tasks.md:15` S0083 `get` is a function (call it with `( )`), not a value
- `reference/lumascript/tasks.md:17` S0083 `get` is a function (call it with `( )`), not a value
- `reference/lumascript/values-and-memory.md:27` S0083 `vec3` is a function (call it with `( )`), not a value

### M-171: docs wrong: features documented as working that the compiler refuses with S0800

What is checked: S0800 (not built yet) in any block. A block that has an earlier error never reaches the code phase, so S0800 shows only in a block whose other errors are fixed. Findings: **4**.

- `reference/services/mods.md:124` S0800 LumaLink cannot build a stream whose events' fields or takes are not written yet yet
- `reference/services/mods.md:142` S0800 LumaLink cannot build a stream whose events' fields or takes are not written yet yet
- `reference/services/system.md:178` S0800 LumaLink cannot build a request whose event's take its value does not size yet
- `reference/services/system.md:179` S0800 LumaLink cannot build a request whose event's take its value does not size yet

### M-176: docs wrong: three service pages tell C modders to import an older version than the header provides

What is checked: a text check, not a compile: the version a service page gives against its header's MAJOR and MINOR. Findings: **14**.

- `reference/services/anim.md:20` gives version 1.0; luma_anim.h is 1.1
- `reference/services/content-model.md:20` gives version 1.0; luma_content_model.h is 1.1
- `reference/services/draw-native.md:14` gives version 1.0; luma_draw_native.h is 1.1
- `reference/services/draw-native.md:14` the table gives version 1.0; luma_draw_native.h is 1.1
- `reference/services/draw-native.md:20` gives version 1.0; luma_draw_native.h is 1.1
- `reference/services/draw-view.md:14` gives version 1.0; luma_draw_view.h is 1.2
- `reference/services/draw-view.md:14` the table gives version 1.0; luma_draw_view.h is 1.2
- `reference/services/draw-view.md:20` gives version 1.0; luma_draw_view.h is 1.2
- `reference/services/input.md:26` gives version 1.3; luma_input.h is 1.4
- `reference/services/input.md:26` the table gives version 1.3; luma_input.h is 1.4
- `reference/services/input.md:34` gives version 1.3; luma_input.h is 1.4
- `reference/services/player.md:14` gives version 1.0; luma_player.h is 1.1
- `reference/services/player.md:14` the table gives version 1.0; luma_player.h is 1.1
- `reference/services/player.md:20` gives version 1.0; luma_player.h is 1.1

### M-177: docs wrong (low): anim.md's limits table gives three limits one description

What is checked: a text check, not a compile: a limits-table row with no description. A compile cannot see this row. Findings: **23**.

- `reference/services/anim.md:27` `LUMA_ANIM_MOST_MARKS` has no description
- `reference/services/anim.md:28` `LUMA_ANIM_MOST_EVENT_ROWS` has no description
- `reference/services/assets.md:29` `LUMA_ASSETS_PROVIDE_MOST` has no description
- `reference/services/audio.md:34` `LUMA_AUDIO_RATE_MOST` has no description
- `reference/services/draw-inst.md:27` `LUMA_DRAW_INSTS_ALL_MOST` has no description
- `reference/services/draw-inst.md:30` `LUMA_DRAW_INST_PARAM_MATERIAL1` has no description
- `reference/services/draw-inst.md:31` `LUMA_DRAW_INST_PARAM_AMBIENT0` has no description
- `reference/services/draw-inst.md:32` `LUMA_DRAW_INST_PARAM_AMBIENT1` has no description
- `reference/services/draw-light.md:27` `LUMA_DRAW_LIGHTS_ALL_MOST` has no description
- `reference/services/draw-light.md:30` `LUMA_DRAW_LIGHT_RADIUS_LEAST` has no description
- `reference/services/draw-light.md:31` `LUMA_DRAW_LIGHT_RADIUS_MOST` has no description
- `reference/services/draw-post.md:28` `LUMA_DRAW_POST_STAGES` has no description
- `reference/services/draw-post.md:30` `LUMA_DRAW_POST_FILE_VERSION` has no description
- `reference/services/draw-post.md:31` `LUMA_DRAW_POST_HEADER_BYTES` has no description
- `reference/services/draw-post.md:32` `LUMA_DRAW_POST_PARAM_BYTES` has no description
- `reference/services/draw-post.md:33` `LUMA_DRAW_POST_READS_DEPTH` has no description
- `reference/services/draw-post.md:34` `LUMA_DRAW_POST_READS_MOTION` has no description
- `reference/services/draw-view.md:27` `LUMA_DRAW_VIEWS_ALL_MOST` has no description
- `reference/services/draw-view.md:30` `LUMA_DRAW_VIEW_FOV_MOST` has no description
- `reference/services/draw.md:28` `LUMA_DRAW_TEXTURE_BYTES_MOST` has no description
- `reference/services/draw.md:33` `LUMA_DRAW_POINTS` has no description
- `reference/services/input.md:44` `LUMA_INPUT_DEV_OPEN_MOST` has no description
- `reference/services/ui.md:27` `LUMA_UI_MOST_PANES` has no description

### N-2015: docs missing: services/draw-view.md has no draw.view 1.1 (main_rig, LumaDrawViewLook, LUMA_DRAW_VIEW_AHEAD_MOST) and says version 1.0

What is checked: a text check, not a compile: a constant, type or function of the service's header or forms that its page never says (the row names draw.view 1.1: `main_rig`, `LumaDrawViewLook`, `LUMA_DRAW_VIEW_AHEAD_MOST`). Findings: **7**.

- `reference/services/draw-native.md` never says: LumaDrawNativeMetal
- `reference/services/draw-view.md` never says: LUMA_DRAW_VIEW_AHEAD_MOST, LumaDrawViewLook, main_cut(), main_rig()
- `reference/services/events.md` never says: LumaEventsEvent
- `reference/services/fs.md` never says: LumaFsEvent
- `reference/services/input.md` never says: LumaInputLook, look(), look_mode()
- `reference/services/player.md` never says: set_drawn()
- `reference/services/time.md` never says: LumaTimeEvent

## Dead links

None.


## Broken blocks

Each line is the error's own line in the page; the block opens at the fence line given.


### reference/lumakit/hud.md

- `reference/lumakit/hud.md:58` - an excerpt of `kit.hud` that is not in LumaKit's source of it (block at line 58, module, column 1)
- `reference/lumakit/hud.md:61` S0049 a `Text` where a `Text` goes (block at line 58, module, column 38)
- `reference/lumakit/hud.md:62` S0049 a `Text` where a `Text` goes (block at line 58, module, column 35)
- `reference/lumakit/hud.md:70` - an excerpt of `kit.hud` that is not in LumaKit's source of it (block at line 70, module, column 1)
- `reference/lumakit/hud.md:73` S0049 a `Counter` where a `Counter` goes (block at line 70, module, column 44)
- `reference/lumakit/hud.md:74` S0049 a `Counter` where a `Counter` goes (block at line 70, module, column 38)
- `reference/lumakit/hud.md:80` - an excerpt of `kit.hud` that is not in LumaKit's source of it (block at line 80, module, column 1)
- `reference/lumakit/hud.md:84` S0049 a `Meter` where a `Meter` goes (block at line 80, module, column 42)
- `reference/lumakit/hud.md:85` S0049 a `Meter` where a `Meter` goes (block at line 80, module, column 36)
- `reference/lumakit/hud.md:91` - an excerpt of `kit.hud` that is not in LumaKit's source of it (block at line 91, module, column 1)
- `reference/lumakit/hud.md:94` S0049 a `Timer` where a `Timer` goes (block at line 91, module, column 43)
- `reference/lumakit/hud.md:95` S0049 a `Timer` where a `Timer` goes (block at line 91, module, column 46)
- `reference/lumakit/hud.md:96` S0049 a `Timer` where a `Timer` goes (block at line 91, module, column 36)

### reference/lumascript/c-and-cpp.md

- `reference/lumascript/c-and-cpp.md:15` S0001 found `->`, expected `(` (block at line 12, module, column 24)

### reference/lumascript/functions-structs-and-enums.md

- `reference/lumascript/functions-structs-and-enums.md:28` S0083 `vec3` is a function (call it with `( )`), not a value (block at line 25, module, column 17)
- `reference/lumascript/functions-structs-and-enums.md:33` S0083 `vec3` is a function (call it with `( )`), not a value (block at line 25, module, column 21)

### reference/lumascript/game-classes.md

- `reference/lumascript/game-classes.md:15` S0001 found `{`, expected `(` (block at line 12, module, column 25)

### reference/lumascript/hooks.md

- `reference/lumascript/hooks.md:23` S0001 found the end of the line, expected `(` (block at line 12, module, column 83)

### reference/lumascript/tasks.md

- `reference/lumascript/tasks.md:15` S0083 `get` is a function (call it with `( )`), not a value (block at line 12, module+fragment, column 22)
- `reference/lumascript/tasks.md:17` S0083 `get` is a function (call it with `( )`), not a value (block at line 12, module+fragment, column 22)

### reference/lumascript/text-and-service-values.md

- `reference/lumascript/text-and-service-values.md:46` S0075 this `net.internet.HttpRequest` lacks its field `timeout_ms`, which has no default (block at line 42, module, column 19)
- `reference/lumascript/text-and-service-values.md:46` S0075 this `net.internet.HttpRequest` lacks its field `flags`, which has no default (block at line 42, module, column 19)

### reference/lumascript/values-and-memory.md

- `reference/lumascript/values-and-memory.md:27` S0083 `vec3` is a function (call it with `( )`), not a value (block at line 24, module+fragment, column 57)

### reference/services/anim.md

- `reference/services/anim.md:113` S0034 `content.model.Model` is not a type (block at line 112, signature, column 19)

### reference/services/assets.md

- `reference/services/assets.md:164` S0049 a `bytes?` where a `u64?` goes (block at line 162, signature, column 19)

### reference/services/content-fx.md

- `reference/services/content-fx.md:41` S0034 `content.Place` is not a type (block at line 40, signature, column 57)
- `reference/services/content-fx.md:53` S0034 `content.model.Model` is not a type (block at line 52, signature, column 19)
- `reference/services/content-fx.md:53` S0034 `content.Place` is not a type (block at line 52, signature, column 67)

### reference/services/content-model.md

- `reference/services/content-model.md:67` S0034 `content.Place` is not a type (block at line 66, signature, column 74)

### reference/services/draw.md

- `reference/services/draw.md:119` S0049 a `fn(_)` where a `fn(draw.Screen)` goes (block at line 118, signature, column 17)
- `reference/services/draw.md:119` S0030 `Event` is not in the module `svc.draw` (block at line 118, signature, column 43)
- `reference/services/draw.md:203` S0067 a `f32?` where a `f32` goes: take its value first with `if let`, `guard let` or `??` (block at line 202, signature, column 23)
- `reference/services/draw.md:215` S0067 a `draw.Vec2?` where a `draw.Vec2` goes: take its value first with `if let`, `guard let` or `??` (block at line 214, signature, column 29)

### reference/services/fs.md

- `reference/services/fs.md:261` S0001 found `export`, expected a name (block at line 258, module, column 6)

### reference/services/input.md

- `reference/services/input.md:240` S0067 a `input.Game?` where a `input.Game` goes: take its value first with `if let`, `guard let` or `??` (block at line 239, signature, column 31)
- `reference/services/input.md:285` S0049 a `text?` where a `u64?` goes (block at line 283, signature, column 19)

### reference/services/mods.md

- `reference/services/mods.md:124` S0800 LumaLink cannot build a stream whose events' fields or takes are not written yet yet (block at line 123, signature, column 10)
- `reference/services/mods.md:142` S0800 LumaLink cannot build a stream whose events' fields or takes are not written yet yet (block at line 141, signature, column 10)

### reference/services/system.md

- `reference/services/system.md:178` S0800 LumaLink cannot build a request whose event's take its value does not size yet (block at line 177, signature, column 43)
- `reference/services/system.md:179` S0800 LumaLink cannot build a request whose event's take its value does not size yet (block at line 177, signature, column 36)

### Sample files

Errors of the files the pages give their sample mods (C, headers), on the line in the page.

None.


## Excerpts of a LumaKit module

Blocks of a LumaKit page that show declarations of its module. Each text is a run of lines of the module's source, which LumaKit's own build compiles, so it is not compiled alone (alone it names the module's other declarations).

- `reference/lumakit/actor.md:100` is in `source/actor.lum` (S0049 alone)
- `reference/lumakit/actor.md:121` is in `source/actor.lum` (S0049 alone)
- `reference/lumakit/area.md:52` is in `source/area.lum` (S0049 alone)
- `reference/lumakit/camera.md:45` is in `source/camera.lum` (S0049 alone)
- `reference/lumakit/gravity.md:47` is in `source/gravity.lum` (S0049 alone)
- `reference/lumakit/gravity.md:63` is in `source/gravity.lum` (S0049 alone)
- `reference/lumakit/item.md:81` is in `source/item.lum` (S0049 alone)
- `reference/lumakit/menu.md:38` is in `source/menu.lum` (S0049 alone)
- `reference/lumakit/net-kit.md:53` is in `source/net/kit.lum` (S0049 alone)
- `reference/lumakit/net-kit.md:73` is in `source/net/kit.lum` (S0049 alone)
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
- `reference/lumakit/stage.md:93` is in `source/stage.lum` (S0049 alone)
- `reference/lumakit/stage.md:206` is in `source/stage.lum` (S0049 alone)
- `reference/lumakit/ui-kit.md:62` is in `source/ui/kit.lum` (S0049 alone)

## Expected errors, shown

Blocks marked `<!-- sample: S0075 -->`: a mistake the page shows on purpose. Each passes because the compiler gives the marked code and no other error.

None.


## Needs its mod

Blocks whose only errors are about something the sample leaves to its mod or to another block. The reason is the compiler's own code. Where `docs/modding/examples/<page name>` exists it was built whole (see Example mods).

- 7 blocks, S0040: an option the mod's luma.json declares
- 5 blocks, S0047: a name the sample does not declare (another block, or the mod's own)
- 4 blocks, S0136: content the mod's own files give (a model, sound, text or movie)
- 1 blocks, S0032: a C header of the mod
- 1 blocks, S0072: a `return` of a fragment: the result type of its function is not in the block
- 1 blocks, S0079: a `self` of a class or struct the sample does not declare
- 1 blocks, S0042: a class the mod declares elsewhere

- `how-tos/testing-a-mod.md:88` S0047
- `how-tos/writing-code-in-c.md:50` S0032
- `reference/lumascript/lifecycle.md:12` S0040
- `reference/lumascript/state-machines.md:12` S0042, S0047, S0079, S0136
- `reference/lumascript/statements-and-expressions.md:12` S0047, S0072
- `reference/lumascript/tests.md:12` S0047
- `reference/test-files.md:218` S0047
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

- `reference/lumascript/detailed-rules.md:193`: an EBNF grammar, not code

Runtime 79 s, 27 builds.
