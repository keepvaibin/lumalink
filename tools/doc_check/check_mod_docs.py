#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 keepvaibin
# SPDX-License-Identifier: GPL-3.0-only
"""Compile gate for the LumaScript samples in docs/modding (rows M-016, M-115, M-120, M-170, M-171, M-176,
M-177 of the mods audit and N-2015 of the ledger).

What it does
  1. Finds every ```lumascript fenced block in every .md under docs/modding, with its file and the line its
     fence opens on.
  2. Compiles every block with LumaLink's own compiler (`lumalink build`), many blocks at a time: each block is a
     module (source/bNNNN.lum) of one scratch mod, and every error is mapped back to <md file>:<line in the md>.
       module      a block that parses as a module is compiled as it is
       fragment    a block that does not parse as a module (statements, an expression) is compiled again as the
                   body of `fn doc_block() { ... }` (`task doc_block()` when it uses `wait`); the wrapper opens
                   on the block's first line, so every line number stays exact
       signature   a function signature without a body (a service's `anim.play(actor: LiveActor, ...) -> anim.Play?`
                   or a LumaKit page's `pub fn text(at: Corner, s: text) -> Text`) is checked by declaring a
                   function with those parameters that calls the real function with them, the documented result
                   as the declared type of the result
       parts       a line that is only `...` cuts the block into parts; each part is compiled alone
     A sample sits in its page: the `use` lines of the blocks before it are in scope, a fragment may name a module
     by its alias without a `use` (`audio.play`), and a block on a LumaKit page may name the page's other
     declarations. A block whose only errors are about something the sample leaves to the mod around it (an
     option, a model or sound of the mod, a name another block declares) is listed under "Needs its mod" with the
     reason, not as broken. The example mods in docs/modding/examples are built whole, in a copy, and their errors
     are listed under their own paths.
     Blocks with an elision inside a line (`{ ... }`) and EBNF grammars are skipped, with the reason.
     Three things a page can say about a block, and how each is checked:
       expected error   the line before the fence is `<!-- sample: S0075 -->` (the docs' own mark, also read by
                        tools/modding/samples_check.py): the block shows that mistake on purpose. It passes only when
                        the compiler gives exactly the marked code(s) and no other error; it is broken when a marked
                        code does not appear (the demo no longer shows its mistake) or any other error appears.
                        Reported under "Expected errors, shown", apart from the clean blocks.
       sample file      the line before the fence is `<!-- sample file: source/grow.c -->`: the block (C, a header,
                        C++, LumaScript) is that file of the page's sample mod. The page's blocks are built in a mod
                        of their own with the page's files written into it at their paths, so a block that calls the
                        C links. The C compiler's errors and a LumaScript file's are mapped to the file's block in
                        the page; a file with errors is left out of the next build, so the blocks that do not need it
                        are still judged. A file is checked even when the page has no block to build (an empty module
                        is built with it). Reported as "Sample files", not among the blocks.
       kit excerpt      a block on the reference page of a LumaKit module (the page has `use kit.hud`) that declares
                        names of it (`pub struct State {...}`) shows a piece of the module's source. Alone it cannot
                        compile: it names the module's other declarations (a function of the module as a value is
                        S0800) and its functions take the module's type of the same name (S0049). The sound check is
                        the text: LumaKit's own build (done first, in the scratch folder) compiles the module, so a
                        block whose lines (each part between `...` lines, in order) are lines of the module's source,
                        one after the other, compiles in it, and is listed under "Excerpts of a LumaKit module". A
                        block that declares names of the module and is not in its source (a name, a type or a field
                        changed, a line added or left out) has no such proof: all its errors are findings (nothing is
                        left to "Needs its mod"), and with the errors the report says the text is not in the module.
                        That also finds a page that has fallen behind its module. Only a block that has errors alone
                        is looked at, and only on a page of a module: a block elsewhere is never taken as an excerpt.
  3. Checks the relative links of every page: the target exists, and for `#anchor` the heading exists (M-016).
  4. Looks at the audit rows and says what findings fall under each (some rows are about things a compile
     cannot check; the report says so).
  5. Writes doc_errors_report.md next to this script and prints a short summary. Exit code 1 when anything is
     broken (a broken block, a sample file with errors, a dead link, an example mod that does not build), 2 when
     it could not run.

How to run (the paths below are the defaults; every one can be changed by a flag)
  python -I tools/doc_check/check_mod_docs.py
  python -I tools/doc_check/check_mod_docs.py --docs <docs/modding> --lumalink <lumalink.exe> \
      --names <game's self-description folder> --sdk <folder with luma.h> --kit <lumakit folder> --work <scratch>

Needs Python 3.8 or later and a built lumalink (this script never runs cargo, the game or the tests). The scratch
folder holds a copy of LumaKit, built once (`use kit.x` reads its interface file code/lumakit.lumi; built again
when LumaKit or lumalink changed since, a stamp file tells), the batch mod and the generated C. Nothing outside the
scratch folder and the report is written.
"""

import argparse
import concurrent.futures
import dataclasses
import json
import os
import re
import shutil
import subprocess
import sys
import time
import unicodedata
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

HERE = Path(__file__).resolve().parent

# The defaults are this repository's: the Nebula tree at nebula/, a debug lumalink, LumaKit's source. The game's
# self-description is LUMA_NAMES, else the target LumaLink comes with (target/debug/targets, as a Setup lays it out).
REPO = Path(__file__).resolve().parent.parent.parent
DEFAULT_DOCS = str(REPO / "nebula" / "docs" / "modding")
DEFAULT_LUMALINK = str(REPO / "target" / "debug" / ("lumalink.exe" if os.name == "nt" else "lumalink"))
DEFAULT_NAMES = os.environ.get("LUMA_NAMES") or str(REPO / "target" / "debug" / "targets" / "nebula-2.0" / "luma")
DEFAULT_SDK = str(REPO / "nebula" / "native" / "include")
DEFAULT_KIT = str(REPO / "lumakit")
DEFAULT_WORK = str(REPO / "target" / "doc-check")
DEFAULT_PLATFORM = "windows-x64"
AUDIT_FILE = Path("docs") / "audit-2026-11-17" / "A-findings-mods.md"   # under the docs' repository root
LEDGER_FILE = Path("docs") / "plan" / "ledger.tsv"

KIT_ALIAS = "docpage"         # the alias a LumaKit page's module is used under, in a signature check
WRAPPER = "doc_block"          # the name of the function a fragment or signature is put in

# Compiler codes whose error says the sample leans on something outside it: the mod's own content or options, a
# name another block or the mod's other files declare. The reason is shown in the report. Everything else is a
# finding about the docs.
NEEDS_ITS_MOD: Dict[str, str] = {
    "S0032": "a C header of the mod",
    "S0034": "a type the sample does not declare (another block, or the mod's own)",
    "S0035": "a type the sample does not declare (another block, or the mod's own)",
    "S0040": "an option the mod's luma.json declares",
    "S0042": "a class the mod declares elsewhere",
    "S0047": "a name the sample does not declare (another block, or the mod's own)",
    "S0048": "a name the sample does not declare (another block, or the mod's own)",
    "S0072": "a `return` of a fragment: the result type of its function is not in the block",
    "S0079": "a `self` of a class or struct the sample does not declare",
    "S0136": "content the mod's own files give (a model, sound, text or movie)",
}
OTHER_MODULE_RE = re.compile(r"\bb\d{4}(?:p\d+)?:\d+")                  # a message that names another module of the batch

MODULE_RE = re.compile(r"^source/(b\d{4}(?:p\d+)?)\.lum$")
DIAG_RE = re.compile(r"^(error|warning|note)\s+([A-Z]\d+):\s*(.*?)\s*\((source/[^():]+\.lum):(\d+):(\d+)\)\s*$")
C_DIAG_RE = re.compile(r"^(.+?):(\d+):(\d+): (?:fatal )?error: (.*)$")     # clang's, with the file's whole path
FILES_ONLY = "b0000"           # an empty module: a mod of sample files alone is built too, so the files are checked


# --------------------------------------------------------------------------------------------------------------
# Data


@dataclasses.dataclass
class Diag:
    code: str
    message: str
    line: int          # in the compiled source; after mapping, the line within the block
    col: int
    file: str = ""
    in_signature: bool = False     # a signature check has everything it needs: every error is a finding

    def needs_reason(self) -> str:
        """Why this error is about the mod around the sample, or "" when it is a finding about the sample."""
        if self.in_signature:
            return ""
        return NEEDS_ITS_MOD.get(self.code, "")


@dataclasses.dataclass
class Block:
    index: int
    page: str          # path relative to the docs folder, with /
    line: int          # line of the opening fence (1-based)
    text: str          # the lines of the block, the fence's indent removed
    skip_reason: str = ""
    expect: List[str] = dataclasses.field(default_factory=list)    # codes of a `<!-- sample: S0075 -->` mark


@dataclasses.dataclass
class SampleFile:
    """A fenced block (C, a header, C++, LumaScript...) marked `<!-- sample file: source/grow.c -->`: a file of the
    sample mod of its page, written into it at that path."""
    page: str
    line: int          # line of the opening fence
    path: str          # in the mod, `source/grow.c`
    text: str
    diags: List["Diag"] = dataclasses.field(default_factory=list)


@dataclasses.dataclass
class Unit:
    """One module of the batch: a block, or a part of a block cut at a `...` line."""
    name: str
    block: Block
    text: str                              # a module, or a fragment to wrap
    context: str = ""                      # lines appended after it (the page's `use` lines)
    spans: Optional[List[Tuple[int, int]]] = None   # signature: (first module line, line within the block)
    signature: bool = False


@dataclasses.dataclass
class Result:
    block: Block
    diags: List[Diag]
    modes: List[str]
    outcome: str       # clean | broken | needs-mod | skipped | expected | kit-excerpt
    strict: bool = False       # every error is a finding: nothing is left to a mod around the block
    excerpt: str = ""          # kit-excerpt: the LumaKit source file the text is in

    @property
    def broken_diags(self) -> List[Diag]:
        if self.outcome in ("expected", "kit-excerpt"):
            return []
        return [d for d in self.diags if d.code not in self.block.expect and (self.strict or not d.needs_reason())]


# --------------------------------------------------------------------------------------------------------------
# Extraction


FENCE_OPEN = re.compile(r"^(\s*)(`{3,}|~{3,})\s*([A-Za-z0-9_+-]*)")


# The comment on the line before a fence (the docs' convention, also read by tools/modding/samples_check.py):
#   <!-- sample: S0075 -->                 the block shows that mistake (`S0075, S0076` for more than one code)
#   <!-- sample file: source/grow.c -->    the block is that file of its page's sample mod (`luma.json` too: the
#                                          page's manifest, in place of the batch's, so its options and needs hold)
# (`<!-- sample: examples/<path> -->` says the block is a file of a worked example: no mark of ours.)
EXPECT_MARK = re.compile(r"^<!--\s*sample:\s*(S\d{4}(?:\s*,\s*S\d{4})*)\s*-->$")
FILE_MARK = re.compile(r"^<!--\s*sample file:\s*(source/[A-Za-z0-9_./-]+|luma\.json)\s*-->$")


def extract_blocks(docs: Path) -> Tuple[List[Block], List[SampleFile]]:
    """The `lumascript` blocks of every page, and the blocks marked as files of their page's sample mod."""
    blocks: List[Block] = []
    files: List[SampleFile] = []
    for page in sorted(docs.rglob("*.md"), key=lambda p: p.relative_to(docs).as_posix()):
        rel = page.relative_to(docs).as_posix()
        lines = page.read_text(encoding="utf-8").split("\n")
        i = 0
        while i < len(lines):
            m = FENCE_OPEN.match(lines[i])
            if not m:
                i += 1
                continue
            indent, fence, lang = len(m.group(1)), m.group(2), m.group(3)
            closer = re.compile(r"^\s*" + re.escape(fence[0]) + "{" + str(len(fence)) + r",}\s*$")
            j, body = i + 1, []
            while j < len(lines) and not closer.match(lines[j]):
                body.append(lines[j])
                j += 1
            mark = lines[i - 1].strip() if i else ""
            text = "\n".join(l[indent:] if l[:indent].strip() == "" else l.lstrip() for l in body)
            as_file = FILE_MARK.match(mark)
            if as_file and ".." not in as_file.group(1):
                files.append(SampleFile(rel, i + 1, as_file.group(1), text + "\n"))
            elif lang == "lumascript":
                expect = EXPECT_MARK.match(mark)
                codes = re.findall(r"S\d{4}", expect.group(1)) if expect else []
                blocks.append(Block(len(blocks) + 1, rel, i + 1, text, expect=codes))
            i = j + 1
    return blocks, files


# --------------------------------------------------------------------------------------------------------------
# Reading the samples


def strip_comments_and_strings(text: str) -> str:
    """The text with `// comments` and the insides of string literals blanked (same length, same lines)."""
    out = []
    for line in text.split("\n"):
        res, in_str, k = [], False, 0
        while k < len(line):
            ch = line[k]
            if in_str:
                if ch == "\\" and k + 1 < len(line):
                    res.append("  ")
                    k += 2
                    continue
                if ch == '"':
                    in_str = False
                    res.append(ch)
                else:
                    res.append(" ")
            elif ch == '"':
                in_str = True
                res.append(ch)
            elif line.startswith("//", k):
                res.append(" " * (len(line) - k))
                break
            else:
                res.append(ch)
            k += 1
        out.append("".join(res))
    return "\n".join(out)


def elision_lines(text: str) -> List[int]:
    """Indexes of the lines that are only `...`."""
    return [i for i, c in enumerate(strip_comments_and_strings(text).split("\n")) if c.strip() in ("...", "\u2026")]


def skip_reason(text: str) -> str:
    code = strip_comments_and_strings(text)
    if not code.strip():
        return "the block holds only comments"
    if code.lstrip().startswith("(*"):
        return "an EBNF grammar, not code"
    kept = "\n".join(c for c in code.split("\n") if c.strip() not in ("...", "\u2026"))
    if re.search(r"(?<![.\w])\.\.\.(?![.\w=])|\u2026", kept):
        return "has an elision (`...`) inside a line, where code is left out"
    return ""


def split_at_elisions(text: str) -> List[str]:
    """The parts of the block between its `...` lines. Each part is padded with empty lines in front, so its
    lines have the numbers they have in the block."""
    lines = text.split("\n")
    parts, start = [], 0
    for mark in elision_lines(text) + [len(lines)]:
        segment = lines[start:mark]
        if any(l.strip() for l in segment):
            parts.append("\n" * start + "\n".join(segment))
        start = mark + 1
    return parts or [text]


def split_top(text: str, sep: str = ",") -> List[str]:
    """Split at `sep` outside brackets (`->` does not count as a closing angle bracket)."""
    text = text.replace("->", "\x00\x01")
    parts, depth, cur = [], 0, []
    for ch in text:
        if ch in "([<{":
            depth += 1
        elif ch in ")]>}":
            depth -= 1
        if ch == sep and depth == 0:
            parts.append("".join(cur))
            cur = []
        else:
            cur.append(ch)
    parts.append("".join(cur))
    return [p.replace("\x00\x01", "->").strip() for p in parts]


def unname_fn_types(ty: str) -> str:
    """`fn(e: anim.Event)?` -> `fn(anim.Event)?` (the documented form names the callback's parameters)."""
    def fix(m: "re.Match[str]") -> str:
        args = [re.sub(r"^\w+\s*:\s*", "", a) for a in split_top(m.group(1))]
        return "fn(" + ", ".join(a for a in args if a) + ")"
    return re.sub(r"\bfn\(([^()]*)\)", fix, ty)


@dataclasses.dataclass
class Shape:
    """`[wait ]path(params)[ -> result]`, the shape of a documented signature."""
    waits: bool
    path: str              # `anim.play`, or `pub fn text` for a LumaKit page
    params: List[str]
    result: Optional[str]


HEAD_RE = re.compile(r"^(wait\s+)?(pub\s+(?:fn|task)\s+\w+|[A-Za-z_]\w*\.[A-Za-z_]\w*)\s*\(", re.S)


def parse_shape(text: str) -> Optional[Shape]:
    t = text.strip()
    m = HEAD_RE.match(t)
    if not m:
        return None
    depth, k = 1, m.end()
    while k < len(t) and depth:
        depth += {"(": 1, ")": -1}.get(t[k], 0)
        k += 1
    if depth:
        return None
    inner, rest = t[m.end():k - 1].strip(), t[k:].strip()
    result = None
    if rest:
        if not rest.startswith("->"):
            return None
        result = " ".join(rest[2:].split())
    params = []
    for p in split_top(inner) if inner else []:
        named = re.match(r"^\w+\s*:\s*(.+?)(?:\s*=\s*[^=].*)?$", p, re.S)
        if p.startswith("fn(") and not named:
            ty = p
        elif named:
            ty = named.group(1)
        else:
            return None
        params.append(unname_fn_types(" ".join(ty.split())))
    return Shape(bool(m.group(1)), " ".join(m.group(2).split()), params, result)


def signature_items(text: str) -> List[Tuple[int, str]]:
    """A block of signatures, one after the other: (line index within the block, text) of each. An item starts
    at a line with no indent once the one before it has closed its parentheses."""
    items: List[Tuple[int, List[str]]] = []
    depth = 0
    for i, line in enumerate(text.split("\n")):
        if not line.strip() or line.lstrip().startswith("//"):
            continue
        if items and (depth > 0 or line[:1].isspace() or line.lstrip().startswith("->")):
            items[-1][1].append(line)
        else:
            items.append((i, [line]))
        depth += line.count("(") - line.count(")")
    return [(i, "\n".join(ls)) for i, ls in items]


@dataclasses.dataclass
class Sources:
    """What a signature may name: services, LumaKit modules, and the page's own types."""
    prefixes: Dict[str, str]       # call prefix -> service (`microphone` -> `audio.microphone`)
    aliases: Dict[str, str]        # alias -> module path (`hud` -> `kit.hud`, `anim` -> `svc.anim`)
    # A prefix two services give (`game`: `game` and `save.game`): the services, and each one's functions, so the
    # function called picks its service (`game.add_galaxy` is `game`'s, `game.get` is `save.game`'s).
    shared: Dict[str, List[str]] = dataclasses.field(default_factory=dict)
    functions: Dict[str, Set[str]] = dataclasses.field(default_factory=dict)

    def service_of(self, path: str) -> Optional[str]:
        """The service a call `prefix.fn` is of; None when no service, or more than one, has it."""
        prefix, _, fn = path.rpartition(".")
        if prefix in self.prefixes:
            return self.prefixes[prefix]
        having = [svc for svc in self.shared.get(prefix, []) if fn in self.functions.get(svc, set())]
        return having[0] if len(having) == 1 else None


def signature_unit(b: Block, ctx: "PageContext", src: Sources) -> Optional[Unit]:
    """A block of signatures as one module: a function for each, calling the real one. None when any item of the
    block is not a signature of a service or of this LumaKit page."""
    items = signature_items(b.text)
    if not items:
        return None
    uses: List[str] = []
    functions: List[Tuple[int, str]] = []         # (line within the block, source of the function)
    alias = KIT_ALIAS            # the page's module under a name of ours: its own may be a keyword (`state`)

    def qualify(ty: str) -> str:
        for n in sorted(ctx.types, key=len, reverse=True):
            ty = re.sub(rf"(?<![\w.]){re.escape(n)}\b", f"{alias}.{n}", ty)
        return ty

    for n, (line, text) in enumerate(items):
        shape = parse_shape(text)
        if not shape:
            return None
        kit = shape.path.startswith("pub ")
        if kit:
            if not ctx.kit_module or shape.waits:
                return None
            callee = f"{alias}.{shape.path.split()[-1]}"
            params = [qualify(p) for p in shape.params]
            result = qualify(shape.result) if shape.result else None
            uses.append(f"use {ctx.kit_module} as {alias}")
            shape.waits = shape.path.startswith("pub task ")      # a library's task is waited for
        else:
            service = src.service_of(shape.path)
            if service is None:
                return None
            callee = shape.path
            params, result = shape.params, shape.result
            uses.append(f"use svc.{service}")
        wanted = " ".join(params) + " " + (result or "")
        uses.extend(implied_uses(wanted, "\n".join(uses), src.aliases).splitlines())
        call = f"{'wait ' if shape.waits else ''}{callee}(" + ", ".join(f"p{i}" for i in range(len(params))) + ")"
        body = f"let r: {result} = {call}" if result else call
        sig = ", ".join(f"p{i}: {t}" for i, t in enumerate(params))
        functions.append((line, f"{'task' if shape.waits else 'fn'} {WRAPPER}{n}({sig}) {{\n    {body}\n}}\n"))
    head = sorted(set(uses))
    out = [l + "\n" for l in head]
    line_no = len(head) + 1
    spans: List[Tuple[int, int]] = []
    for line, source in functions:
        spans.append((line_no, line + 1))
        out.append(source)
        line_no += source.count("\n")
    return Unit(f"b{b.index:04d}", b, "".join(out), spans=spans, signature=True)


def wrap_fragment(text: str) -> str:
    """The block as the body of a function. Leading `use` lines and comments stay at the top, and the wrapper
    opens on the first other line, so no line moves."""
    lines = text.split("\n")
    code = strip_comments_and_strings(text).split("\n")
    first = next((i for i, c in enumerate(code) if c.strip() and not c.lstrip().startswith("use ")), len(lines))
    if first >= len(lines):
        return text + "\n"
    keyword = "task" if re.search(r"\bwait\b", "\n".join(code)) else "fn"
    lines[first] = f"{keyword} {WRAPPER}() {{ " + lines[first]
    return "\n".join(lines) + "\n}\n"


# --------------------------------------------------------------------------------------------------------------
# What a page gives its blocks: the `use` lines of the blocks before, and for a LumaKit page the module's names


USE_RE = re.compile(r"^use\s+(?:optional\s+)?((?:kit|svc)\.[\w.]+)(?:\s+as\s+(\w+))?\s*$")
DECL_RE = re.compile(r"^pub\s+(?:fn|struct|enum|class|task|let|var|type)\s+(\w+)", re.M)
TYPE_RE = re.compile(r"^pub\s+(?:struct|enum|class|type)\s+(\w+)", re.M)


@dataclasses.dataclass
class PageContext:
    uses: List[str]            # the `use` lines of the blocks before this one, in order
    kit_module: str = ""       # `kit.hud` when the page has a block `use kit.hud` (a LumaKit reference page)
    declared: Dict[int, List[str]] = dataclasses.field(default_factory=dict)   # block index -> pub names it declares
    types: frozenset = frozenset()                                              # the pub types of the page


def bound_name(use_line: str) -> str:
    m = USE_RE.match(use_line.strip())
    if not m:
        return use_line
    return m.group(2) or m.group(1).rsplit(".", 1)[-1]


def page_contexts(blocks: List[Block]) -> Dict[int, PageContext]:
    out: Dict[int, PageContext] = {}
    by_page: Dict[str, List[Block]] = {}
    for b in blocks:
        by_page.setdefault(b.page, []).append(b)
    for page_blocks in by_page.values():
        kit = ""
        for b in page_blocks:
            for line in b.text.split("\n"):
                m = USE_RE.match(line)
                if m and m.group(1).startswith("kit."):
                    kit = kit or m.group(1)
        code = {b.index: strip_comments_and_strings(b.text) for b in page_blocks}
        declared = {i: DECL_RE.findall(t) for i, t in code.items()}
        types = frozenset(n for t in code.values() for n in TYPE_RE.findall(t))
        seen: List[str] = []
        for b in page_blocks:
            out[b.index] = PageContext(list(seen), kit, declared, types)
            for line in b.text.split("\n"):
                if USE_RE.match(line.strip()) and line.strip() not in seen:
                    seen.append(line.strip())
    return out


def implied_uses(code: str, have: str, aliases: Dict[str, str]) -> str:
    """`use` lines for the modules the code names by their alias (`item.Gives`, `audio.play`) that `have` lacks:
    the sample is read as an excerpt of a file that has them."""
    code = strip_comments_and_strings(code)
    names = {m.group(1) for m in re.finditer(r"(?<![\w.])([A-Za-z_]\w*)\.(?=[A-Za-z_])", code)}
    bound = {bound_name(l) for l in have.split("\n") if USE_RE.match(l.strip())}
    lines = []
    for alias in sorted(names):
        target = aliases.get(alias)
        if target and alias not in bound:
            lines.append(f"use {target}\n")
    return "".join(lines)


def context_text(b: Block, ctx: PageContext, aliases: Dict[str, str], implied: bool) -> str:
    """Lines appended after a block: the page's earlier `use` lines the block does not say itself, and on a
    LumaKit page a `use` of the names the page's other blocks declare. Appended, so no line moves."""
    own_lines = [l.strip() for l in b.text.split("\n")]
    own_names = {bound_name(l) for l in own_lines if USE_RE.match(l)}
    lines: List[str] = []
    for u in ctx.uses:
        if u not in own_lines and bound_name(u) not in own_names and bound_name(u) not in {bound_name(x) for x in lines}:
            lines.append(u)
    if ctx.kit_module:
        mine = set(ctx.declared.get(b.index, []))
        names = sorted({n for i, ns in ctx.declared.items() if i != b.index for n in ns} - mine)
        if names:
            lines.append(f"use {ctx.kit_module}.{{{', '.join(names)}}}")
    text = "".join(l + "\n" for l in lines)
    if implied:
        text += implied_uses(b.text, b.text + "\n" + text, aliases)
    return text


def module_aliases(kit: Path, services: Dict[str, str]) -> Dict[str, str]:
    """alias -> module path: `hud` -> `kit.hud` from LumaKit's source folder, `anim` -> `svc.anim` from the
    services (the ones with functions). An alias that two modules would give is left out."""
    pairs = [(k, "svc." + v) for k, v in services.items()]
    src = kit / "source"
    for f in sorted(src.rglob("*.lum")) if src.is_dir() else []:
        mod = ".".join(f.relative_to(src).with_suffix("").parts)
        pairs.append((mod.rsplit(".", 1)[-1], "kit." + mod))
    found: Dict[str, str] = {}
    clash: Set[str] = set()
    for alias, target in pairs:
        if alias in found and found[alias] != target:
            clash.add(alias)
        found[alias] = target
    return {a: t for a, t in found.items() if a not in clash}


def service_headers(sdk: Path) -> Dict[str, Path]:
    """The services the SDK's headers define (a LUMA_<NAME>_MAJOR): name -> header, `draw.view` -> luma_draw_view.h."""
    found: Dict[str, Path] = {}
    for h in sorted(sdk.glob("luma_*.h")):
        name = h.stem[len("luma_"):].replace("_", ".")
        macro = "LUMA_" + name.replace(".", "_").upper() + "_MAJOR"
        if re.search(rf"#define\s+{macro}\b", h.read_text(encoding="utf-8", errors="replace")):
            found[name] = h
    return found


# --------------------------------------------------------------------------------------------------------------
# LumaLink


def parse_diag(line: str) -> Optional[Tuple[str, Diag]]:
    m = DIAG_RE.match(line)
    if not m:
        return None
    return m.group(1), Diag(m.group(2), m.group(3), int(m.group(5)), int(m.group(6)), m.group(4))


class Compiler:
    def __init__(self, lumalink: str, names: str, sdk: str, kit: str, work: Path, platform: str):
        self.lumalink, self.names, self.sdk, self.kit, self.work, self.platform = lumalink, names, sdk, kit, work, platform
        self.mods = work / "kit"
        self.builds = 0
        self.env = dict(os.environ)
        self.env["LUMA_INCLUDE"] = sdk

    def run(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run([self.lumalink, *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              text=True, encoding="utf-8", errors="replace", env=self.env)

    def build(self, folder: Path, scratch: Path) -> Tuple[int, List[str]]:
        self.builds += 1
        shutil.rmtree(scratch, ignore_errors=True)
        cp = self.run("build", str(folder), "--names", self.names, "--sdk", self.sdk, "--no-installed",
                      "--platform", self.platform, "--mods", str(self.mods), "--work", str(scratch))
        return cp.returncode, (cp.stdout + cp.stderr).splitlines()

    def prepare_kit(self) -> None:
        """Copy LumaKit into the scratch folder and build it once: `use kit.x` reads code/lumakit.lumi. A copy built
        before from another LumaKit or another LumaLink (the stamp tells) is built again."""
        target = self.mods / "lumakit"
        stamp = self.mods / "lumakit.stamp"
        wanted = self.kit_stamp()
        if (target / "code" / "lumakit.lumi").is_file() and stamp.is_file() and stamp.read_text() == wanted:
            return
        shutil.rmtree(target, ignore_errors=True)
        shutil.copytree(self.kit, target)
        code, out = self.build(target, self.work / "kit-work")
        if code != 0 or not (target / "code" / "lumakit.lumi").is_file():
            sys.exit("LumaKit did not build in the scratch folder:\n" + "\n".join(out[-20:]))
        stamp.write_text(wanted)

    def kit_stamp(self) -> str:
        """What the built copy of LumaKit depends on: the size and time of lumalink and of every file of LumaKit."""
        def of(f: Path) -> str:
            st = f.stat()
            return f"{f.as_posix()} {st.st_size} {st.st_mtime_ns}"
        files = sorted(p for p in Path(self.kit).rglob("*") if p.is_file())
        return "\n".join([of(Path(self.lumalink))] + [of(p) for p in files])

    def services(self) -> Tuple[Dict[str, str], Dict[str, List[str]]]:
        """The call prefix of each service (`microphone` -> `audio.microphone`), from `lumalink services --forms`;
        and each prefix two or more services give, with those services."""
        cp = self.run("services", "--forms", "--sdk", self.sdk)
        found: Dict[str, List[str]] = {}
        for line in cp.stdout.splitlines():
            parts = line.split("\t")
            if len(parts) >= 4 and parts[0] == "form":
                prefix = parts[3].split("(")[0].rsplit(".", 1)[0]
                if parts[1] not in found.setdefault(prefix, []):
                    found[prefix].append(parts[1])
        return ({p: s[0] for p, s in found.items() if len(s) == 1}, {p: s for p, s in found.items() if len(s) > 1})

    def functions(self) -> Dict[str, Set[str]]:
        """service -> the names of its functions."""
        found: Dict[str, Set[str]] = {}
        for line in self.run("services", "--forms", "--sdk", self.sdk).stdout.splitlines():
            parts = line.split("\t")
            if len(parts) >= 3 and parts[0] == "form":
                found.setdefault(parts[1], set()).add(parts[2])
        return found

    def compile_modules(self, modules: Dict[str, str], tag: str, files: Optional[Dict[str, str]] = None,
                        file_diags: Optional[Dict[str, List[Diag]]] = None) -> Dict[str, List[Diag]]:
        """Compile the modules (name -> source) as one scratch mod; the errors of each module.

        `files` (path in the mod -> text) are the page's sample files, written into the mod. Their errors (clang's,
        or a LumaScript file's) go to `file_diags`, and a file that has errors is left out of the next build, so the
        modules that do not need it are still checked.

        Parse errors stop the check phase, and the check phase stops the code phase, so a module whose errors
        are found leaves the batch and the build runs again, until it passes. Two modules that cannot be in one
        mod (a second `on step`) are told apart by an error that names the other: the later one is built in a
        batch of its own. A failure no module owns (the C compiler) is cut in halves to find its module."""
        result: Dict[str, List[Diag]] = {name: [] for name in modules}
        files = dict(files or {})
        pending, deferred = sorted(modules), []
        folder = self.work / f"mod-{tag}"
        while pending:
            self.write_mod(folder, {n: modules[n] for n in pending}, files)
            code, out = self.build(folder, self.work / f"work-{tag}")
            errors = [d for d in map(parse_diag, out) if d and d[0] == "error"]
            if code == 0 and not errors:
                break
            in_files: Dict[str, List[Diag]] = {}
            for _, d in errors:
                if d.file in files:
                    in_files.setdefault(d.file, []).append(d)
            for d in c_diags(out, folder):
                if d.file in files:
                    in_files.setdefault(d.file, []).append(d)
            if in_files:
                for path, ds in in_files.items():
                    if file_diags is not None:
                        file_diags.setdefault(path, []).extend(ds)
                    del files[path]
                continue
            by_module: Dict[str, List[Diag]] = {}
            for _, d in errors:
                m = MODULE_RE.match(d.file)
                if m and m.group(1) in modules:
                    by_module.setdefault(m.group(1), []).append(d)
            if by_module:
                for name, ds in by_module.items():
                    if any(OTHER_MODULE_RE.search(d.message) for d in ds):
                        deferred.append(name)
                    else:
                        result[name] = ds
                pending = [n for n in pending if n not in by_module]
                continue
            if len(pending) == 1:
                result[pending[0]] = [Diag("-", "the build failed: " + " | ".join(out[-3:]).strip(), 1, 1)]
                break
            half = len(pending) // 2
            for i, part in enumerate((pending[:half], pending[half:])):
                result.update(self.compile_modules({n: modules[n] for n in part}, f"{tag}-{i}", files, file_diags))
            break
        if deferred:
            result.update(self.compile_modules({n: modules[n] for n in deferred}, f"{tag}-d", files, file_diags))
        return result

    def write_mod(self, folder: Path, modules: Dict[str, str], files: Optional[Dict[str, str]] = None) -> None:
        shutil.rmtree(folder / "source", ignore_errors=True)
        (folder / "source").mkdir(parents=True, exist_ok=True)
        manifest = (
            '{\n  "format": "1.0",\n  "id": "doc-check",\n  "version": "1.0.0",\n  "name": "doc-check",\n'
            '  "summary": "Batch of documentation samples.",\n  "authors": ["doc-check"],\n'
            '  "game": {"id": "RMG"},\n  "needs": [{"id": "lumakit", "version": ">=1.0.0"}]\n}\n')
        (folder / "luma.json").write_text(manifest, encoding="utf-8")
        for name, text in modules.items():
            (folder / "source" / f"{name}.lum").write_text(text, encoding="utf-8", newline="\n")
        for path, text in (files or {}).items():
            target = folder / path
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8", newline="\n")


def c_diags(out: List[str], folder: Path) -> List[Diag]:
    """The errors clang printed for a file of the mod (`<whole path>:4:12: error: ...`), as `source/grow.c`."""
    found: List[Diag] = []
    for line in out:
        m = C_DIAG_RE.match(line.strip())
        if not m:
            continue
        try:
            rel = os.path.relpath(os.path.abspath(m.group(1)), os.path.abspath(folder)).replace("\\", "/")
        except ValueError:                                  # another drive: not a file of the mod
            continue
        if not rel.startswith(".."):
            found.append(Diag("clang", m.group(4).strip(), int(m.group(2)), int(m.group(3)), rel))
    return found


# --------------------------------------------------------------------------------------------------------------
# Compiling the blocks


def make_units(blocks: List[Block], ctxs: Dict[int, PageContext], src: Sources) -> List[Unit]:
    units: List[Unit] = []
    for b in blocks:
        b.skip_reason = skip_reason(b.text)
        if b.skip_reason:
            continue
        sig = signature_unit(b, ctxs[b.index], src) if not elision_lines(b.text) else None
        if sig:
            units.append(sig)
            continue
        parts = split_at_elisions(b.text)
        for k, part in enumerate(parts):
            name = f"b{b.index:04d}" + (f"p{k + 1}" if len(parts) > 1 else "")
            units.append(Unit(name, b, part, context_text(b, ctxs[b.index], src.aliases, bool(ctxs[b.index].kit_module))))
    return units


def map_signature(d: Diag, spans: List[Tuple[int, int]]) -> Diag:
    """A signature error is on the line of the signature it comes from."""
    line = spans[0][1]
    for start, block_line in spans:
        if start <= d.line:
            line = block_line
    return dataclasses.replace(d, line=line, in_signature=True)


def lines_of(text: str) -> List[str]:
    """The lines of a text without their indent, and without the empty ones."""
    return [l.strip() for l in text.split("\n") if l.strip()]


def text_in_source(text: str, source: str) -> bool:
    """Whether the lines of the block (each part between `...` lines, in their order) are lines of the source, one
    after the other."""
    have, at = lines_of(source), 0
    for part in split_at_elisions(text):
        want = lines_of(part)
        for i in range(at, len(have) - len(want) + 1):
            if have[i:i + len(want)] == want:
                at = i + len(want)
                break
        else:
            return False
    return True


def kit_excerpt(b: Block, ctx: PageContext, kit: Path) -> Optional[str]:
    """An excerpt of a LumaKit module: a block on the page of a module (the page has `use kit.hud`) that declares
    names of it (`pub struct State {...}`). The module's source file when the block's text is in it, "" when it is
    not, None when the block is no such excerpt.

    Compiled alone, an excerpt cannot be right: it is a part of its module, which names the module's other
    declarations (a function of the module as a value, S0800) and has the types its functions take (two types of
    one name, S0049). LumaKit's own build is the proof that the module's text compiles, so an excerpt whose text is
    in the module's source compiles with it. A text that is not in the module (a name or a type changed, a line
    added) has no such proof: its errors count as they are."""
    if not ctx.kit_module or not ctx.declared.get(b.index):
        return None
    source = kit / "source" / Path(*ctx.kit_module.split(".")[1:]).with_suffix(".lum")
    if source.is_file() and text_in_source(b.text, source.read_text(encoding="utf-8")):
        return source.relative_to(kit).as_posix()
    return ""


def classify(r: Result, ctx: PageContext, kit: Path) -> None:
    """The outcome of a block whose errors are known: a mistake it is marked to show, an excerpt of a LumaKit
    module, or what its errors say."""
    b = r.block
    if b.expect:
        codes = {d.code for d in r.diags}
        missing = [c for c in b.expect if c not in codes]
        r.strict = True                                  # the marked code and no other error
        if missing:
            r.diags.append(Diag("-", f"the block is marked to show {', '.join(missing)}, and the compiler does not "
                                     f"give {'it' if len(missing) == 1 else 'them'}", 0, 1))
        r.outcome = "expected" if codes == set(b.expect) else "broken"
    elif r.diags:
        found = kit_excerpt(b, ctx, kit)
        if found:
            r.outcome, r.excerpt = "kit-excerpt", found
            return
        if found == "":
            r.strict = True
            r.diags.append(Diag("-", f"an excerpt of `{ctx.kit_module}` that is not in LumaKit's source of it", 0, 1))
        r.outcome = "broken" if r.broken_diags else "needs-mod"
    r.diags.sort(key=lambda d: (d.line, d.col))


def compile_blocks(blocks: List[Block], files: List[SampleFile], cc: Compiler, src: Sources) -> List[Result]:
    ctxs = page_contexts(blocks)
    units = make_units(blocks, ctxs, src)
    by_name = {u.name: u for u in units}
    page_files: Dict[str, Dict[str, str]] = {}
    for f in files:
        page_files.setdefault(f.page, {})[f.path] = f.text
    file_diags: Dict[str, Dict[str, List[Diag]]] = {}          # page -> path -> errors of the file

    def compile_all(texts: Dict[str, str], tag: str, with_files: bool) -> Dict[str, List[Diag]]:
        """Compile the modules. Those of a page with sample files are built in a mod of their own, with the files."""
        groups: Dict[str, Dict[str, str]] = {"": {}}
        for page in page_files if with_files else ():
            groups[page] = {FILES_ONLY: ""}
        for name, text in texts.items():
            page = by_name[name].block.page
            groups.setdefault(page if page in page_files else "", {})[name] = text
        found: Dict[str, List[Diag]] = {}
        for k, (page, mods) in enumerate(sorted(groups.items())):
            if mods:
                found.update(cc.compile_modules(mods, tag if not page else f"{tag}-f{k}", page_files.get(page),
                                                file_diags.setdefault(page, {}) if with_files else None))
        found.pop(FILES_ONLY, None)
        return found

    plain = {u.name: u.text + "\n" + u.context for u in units if not u.signature}
    sigs = {u.name: u.text for u in units if u.signature}
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        f_plain = pool.submit(compile_all, plain, "module", True)
        f_sigs = pool.submit(cc.compile_modules, sigs, "signature") if sigs else None
        first = f_plain.result()
        sig_diags = f_sigs.result() if f_sigs else {}

    # a module that does not parse is compiled again as the body of a function; that is taken when it parses,
    # and is not a list of declarations (an item inside a function is S0017)
    wrapped = {}
    for n, ds in first.items():
        if ds and all(d.code == "S0001" for d in ds):
            u = by_name[n]
            wrapped[n] = wrap_fragment(u.text) + context_text(u.block, ctxs[u.block.index], src.aliases, True)
    again = compile_all(wrapped, "fragment", False) if wrapped else {}

    per_block: Dict[int, Tuple[List[Diag], List[str]]] = {}

    def add(u: Unit, ds: List[Diag], mode: str) -> None:
        got = per_block.setdefault(u.block.index, ([], []))
        got[0].extend(ds)
        if mode not in got[1]:
            got[1].append(mode)

    for name in sorted(first):
        u, ds, mode = by_name[name], first[name], "module"
        if name in again and not any(d.code in ("S0001", "S0017") for d in again[name]):
            ds, mode = again[name], "fragment"
        add(u, ds, mode)
    for name in sorted(sig_diags):
        u = by_name[name]
        add(u, [map_signature(d, u.spans or [(1, 1)]) for d in sig_diags[name]], "signature")

    results: List[Result] = []
    for b in blocks:
        if b.skip_reason:
            results.append(Result(b, [], ["skipped"], "skipped"))
            continue
        ds, modes = per_block[b.index]
        last = len(b.text.split("\n"))
        ds = [dataclasses.replace(d, line=min(d.line, last)) for d in ds]      # a line of the appended `use` lines
        ds.sort(key=lambda d: (d.line, d.col))
        r = Result(b, ds, modes, "clean")
        if ds or b.expect:
            classify(r, ctxs[b.index], Path(cc.kit))
        results.append(r)
    results.sort(key=lambda r: (r.block.page, r.block.line))
    for f in files:
        f.diags = file_diags.get(f.page, {}).get(f.path, [])
    return results


def md_line(b: Block, d: Diag) -> int:
    return b.line + d.line


# --------------------------------------------------------------------------------------------------------------
# Example mods


@dataclasses.dataclass
class ExampleResult:
    path: str                  # relative to docs
    diags: List[Diag]
    note: str = ""


def find_examples(docs: Path) -> List[Path]:
    root = docs / "examples"
    if not root.is_dir():
        return []
    found = [p.parent for p in root.rglob("luma.json") if (p.parent / "source").is_dir()]
    return sorted(found, key=lambda p: p.relative_to(docs).as_posix())


def is_library(folder: Path) -> bool:
    """Whether the mod in `folder` is a library (its luma.json's `library` is true)."""
    try:
        return json.loads((folder / "luma.json").read_text(encoding="utf-8")).get("library") is True
    except (OSError, ValueError):
        return False


def mod_id(folder: Path) -> str:
    return json.loads((folder / "luma.json").read_text(encoding="utf-8"))["id"]


def build_example(cc: Compiler, docs: Path, folder: Path) -> ExampleResult:
    """Build an example mod in a copy (a build writes into its folder) and give its errors."""
    rel = folder.relative_to(docs).as_posix()
    flat = rel.replace("/", "__")                   # a mod can hold another (balloon-world/tests/server)
    copy = cc.work / "examples" / flat
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(folder, copy)
    code, out = cc.build(copy, cc.work / "examples-work" / flat)
    diags = []
    for line in out:
        parsed = parse_diag(line)
        if parsed and parsed[0] == "error":
            d = parsed[1]
            d.file = f"{rel}/{d.file}"
            diags.append(d)
    note = ""
    if code != 0 and not diags:
        note = "the build failed: " + " | ".join(l for l in out if l.strip())[-300:]
    return ExampleResult(rel, diags, note)


# --------------------------------------------------------------------------------------------------------------
# Links


LINK_RE = re.compile(r"(?<!\!)\[(?:[^\]\\]|\\.)*\]\(\s*<?([^)\s>]*)>?(?:\s+\"[^\"]*\")?\s*\)")
IMG_RE = re.compile(r"!\[(?:[^\]\\]|\\.)*\]\(\s*<?([^)\s>]*)>?(?:\s+\"[^\"]*\")?\s*\)")
REF_RE = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*<?(\S+?)>?(?:\s+.*)?$")


def slug(heading: str) -> str:
    """The anchor GitHub and the docs site give a heading (github-slugger): lower case, spaces to hyphens, and
    only letters, digits, `_` and `-` kept."""
    h = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", heading).replace("`", "")
    h = re.sub(r"<[^>]+>", "", h).strip().lower()
    out = []
    for ch in h:
        if ch == " " or ch == "-":
            out.append("-")
        elif ch == "_" or unicodedata.category(ch)[0] in "LN" or unicodedata.category(ch) in ("Mn", "Mc"):
            out.append(ch)
    return "".join(out)


def toggle_fence(line: str, current: Optional[str]) -> Tuple[bool, Optional[str]]:
    """(is a fence line, the fence character open after it)."""
    f = re.match(r"^\s*(`{3,}|~{3,})", line)
    if not f:
        return False, current
    ch = f.group(1)[0]
    return True, (None if current == ch else (current or ch))


class Anchors:
    def __init__(self) -> None:
        self.cache: Dict[Path, Set[str]] = {}

    def of(self, page: Path) -> Set[str]:
        if page in self.cache:
            return self.cache[page]
        found: Set[str] = set()
        seen: Dict[str, int] = {}
        fence: Optional[str] = None
        for line in page.read_text(encoding="utf-8").split("\n"):
            is_fence, fence = toggle_fence(line, fence)
            if is_fence or fence:
                continue
            h = re.match(r"^\s{0,3}#{1,6}\s+(.*?)\s*#*\s*$", line)
            if h:
                text = h.group(1)
                custom = re.search(r"\{#([\w-]+)\}\s*$", text)
                if custom:
                    found.add(custom.group(1))
                    text = text[:custom.start()].strip()
                s = slug(text)
                n = seen.get(s, 0)
                seen[s] = n + 1
                found.add(s if n == 0 else f"{s}-{n}")
            found.update(re.findall(r"<a\s+[^>]*?(?:id|name)=\"([^\"]+)\"", line))
        self.cache[page] = found
        return found


@dataclasses.dataclass
class DeadLink:
    page: str
    line: int
    target: str
    why: str


def check_links(docs: Path) -> Tuple[int, List[DeadLink]]:
    anchors = Anchors()
    dead: List[DeadLink] = []
    total = 0
    for page in sorted(docs.rglob("*.md"), key=lambda p: p.relative_to(docs).as_posix()):
        rel = page.relative_to(docs).as_posix()
        fence: Optional[str] = None
        for n, line in enumerate(page.read_text(encoding="utf-8").split("\n"), 1):
            is_fence, fence = toggle_fence(line, fence)
            if is_fence or fence:
                continue
            text = re.sub(r"`[^`]*`", "", line)       # a link shown as code is not a link
            targets = LINK_RE.findall(text) + IMG_RE.findall(text)
            ref = REF_RE.match(text)
            if ref:
                targets.append(ref.group(1))
            for target in targets:
                if not target or re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target) or target.startswith("//"):
                    continue
                total += 1
                path_part, _, frag = target.partition("#")
                if not path_part:
                    dest = page
                elif path_part.startswith("/"):
                    dest = docs / path_part.lstrip("/")
                else:
                    dest = page.parent / path_part
                dest = Path(os.path.normpath(dest))
                if path_part and not dest.exists():
                    dead.append(DeadLink(rel, n, target, "the file does not exist"))
                elif frag and dest.is_file() and dest.suffix == ".md" and frag.lower() not in {a.lower() for a in anchors.of(dest)}:
                    where = "this page" if dest == page else (dest.relative_to(docs).as_posix() if docs in dest.parents else str(dest))
                    dead.append(DeadLink(rel, n, target, f"no heading `#{frag}` in {where}"))
    return total, dead


# --------------------------------------------------------------------------------------------------------------
# Text checks the audit rows ask for: service pages against the SDK's headers (M-176, M-177, N-2015) and inline code
# that writes a call without `()` (M-115, M-120). A compile cannot see these: they are not in fenced blocks.


@dataclasses.dataclass
class Finding:
    row: str
    where: str
    what: str


def check_service_pages(docs: Path, sdk: Path, functions: Dict[str, Set[str]]) -> List[Finding]:
    findings: List[Finding] = []
    headers = service_headers(sdk)
    for page in sorted((docs / "reference" / "services").glob("*.md"), key=lambda p: p.name):
        rel = page.relative_to(docs).as_posix()
        lines = page.read_text(encoding="utf-8").split("\n")
        text = "\n".join(lines)
        m = re.search(r"LUMA_SERVICE\(slot,\s*\"([\w.]+)\"", text)
        if not m or m.group(1) not in headers:
            continue
        service, header = m.group(1), headers[m.group(1)]
        h = header.read_text(encoding="utf-8", errors="replace")
        macro = "LUMA_" + service.replace(".", "_").upper()
        major = re.search(rf"#define\s+{macro}_MAJOR\s+(\d+)", h)
        minor = re.search(rf"#define\s+{macro}_MINOR\s+(\d+)", h)
        if major and minor:
            real = f"{major.group(1)}.{minor.group(1)}"
            own = functions.get(service, set())
            for n, line in enumerate(lines, 1):
                for v in re.findall(rf"LUMA_SERVICE\(slot,\s*\"{re.escape(service)}\",\s*\"([\d.]+)\"\)", line):
                    # An earlier minor version is right where the line names what needs it ("Import 1.1 for
                    # main_rig"): a C mod may import the version its calls need. The page's own import (the table's
                    # line) is always the header's.
                    earlier = v.split(".")[0] == major.group(1) and v.count(".") == 1 and int(v.split(".")[1]) < int(minor.group(1))
                    names_its_call = not line.startswith("|") and any(re.search(rf"\b{re.escape(f)}\b", line) for f in own)
                    if v != real and not (earlier and names_its_call):
                        findings.append(Finding("M-176", f"{rel}:{n}", f"gives version {v}; {header.name} is {real}"))
                t = re.match(rf"^\|\s*`{re.escape(service)}`\s*\|\s*([\d.]+)\s*\|", line)
                if t and t.group(1) != real:
                    findings.append(Finding("M-176", f"{rel}:{n}", f"the table gives version {t.group(1)}; {header.name} is {real}"))
        for n, line in enumerate(lines, 1):                  # a limits-table row with no description
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if line.startswith("|") and len(cells) == 3 and re.fullmatch(r"`LUMA_[A-Z0-9_]+`", cells[0]) and cells[1] and not cells[2]:
                findings.append(Finding("M-177", f"{rel}:{n}", f"{cells[0]} has no description"))
        missing = []
        for const in sorted(set(re.findall(rf"#define\s+({macro}_[A-Z0-9_]+)\b", h))):
            # the version, the include guard and the service's name and permission are in the page's first table
            if not const.endswith(("_MAJOR", "_MINOR", "_H", "_NAME", "_PERMISSION")) and const not in text:
                missing.append(const)
        for typ in sorted(set(re.findall(r"\bLuma[A-Z]\w*", h))):
            if typ.endswith("Service"):
                continue                      # the C struct of the service's function table
            if re.search(rf"typedef\b[^;]*\b{typ}\s*;|\}}\s*{typ}\s*;|struct\s+{typ}\b|enum\s+{typ}\b", h) and typ not in text:
                missing.append(typ)
        for fn in sorted(functions.get(service, ())):
            if not re.search(rf"\b{re.escape(fn)}\b", text):
                missing.append(fn + "()")
        if missing:
            findings.append(Finding("N-2015", rel, "never says: " + ", ".join(missing)))
    return findings


INLINE_PROBES = [
    # (pattern over the text of an inline code span, row, what)
    (re.compile(r"\b(?:if|guard) let \w+ = ((?:\w+::)+\w+)\s*(?:\{|else|,|$)"), "M-115",
     "a game function used as a value, without `()` (S0083)"),
    (re.compile(r"((?:\w+::)+\w+)\s*\?\?"), "M-120", "a game function used as a value, without `()` (S0083)"),
    (re.compile(r"(?<![=!<>])=\s*vec3\s*(?:[,)};]|$)"), "M-120", "`vec3` alone used as a value (S0083)"),
]


def check_inline_code(docs: Path) -> List[Finding]:
    findings: List[Finding] = []
    for page in sorted((docs / "reference" / "lumascript").glob("*.md"), key=lambda p: p.name):
        rel = page.relative_to(docs).as_posix()
        fence: Optional[str] = None
        for n, line in enumerate(page.read_text(encoding="utf-8").split("\n"), 1):
            is_fence, fence = toggle_fence(line, fence)
            if is_fence or fence:
                continue
            for span in re.findall(r"`([^`]+)`", line):
                for pattern, row, what in INLINE_PROBES:
                    if pattern.search(span):
                        findings.append(Finding(row, f"{rel}:{n}", f"`{span}`: {what}"))
    return findings


# --------------------------------------------------------------------------------------------------------------
# Audit rows


ROWS = ["M-016", "M-115", "M-120", "M-170", "M-171", "M-176", "M-177", "N-2015"]

ROW_NOTES = {
    "M-016": "the link check: dead relative links and anchors in every page.",
    "M-115": "S0083 (a call written without `()`) in the blocks of reference/lumascript/detailed-rules.md, and the "
             "same form in inline code of reference/lumascript pages (a text check).",
    "M-120": "S0083 and S0053 (a call written without `()`, `vec3` alone as a value) in the blocks of "
             "reference/lumascript, and the same forms in inline code (a text check). M-115 is a subset of it.",
    "M-170": "S0083 in the blocks of the four pages the row names (functions-structs-and-enums, hooks, "
             "values-and-memory, tasks).",
    "M-171": "S0800 (not built yet) in any block. A block that has an earlier error never reaches the code phase, so "
             "S0800 shows only in a block whose other errors are fixed.",
    "M-176": "a text check, not a compile: the version a service page gives against its header's MAJOR and MINOR.",
    "M-177": "a text check, not a compile: a limits-table row with no description. A compile cannot see this row.",
    "N-2015": "a text check, not a compile: a constant, type or function of the service's header or forms that its "
              "page never says (the row names draw.view 1.1: `main_rig`, `LumaDrawViewLook`, "
              "`LUMA_DRAW_VIEW_AHEAD_MOST`).",
}


def row_title(root: Path, row: str) -> str:
    try:
        if row.startswith("N-"):
            for line in (root / LEDGER_FILE).read_text(encoding="utf-8").splitlines():
                if line.startswith(row + "\t"):
                    return max(line.split("\t"), key=len).strip()      # the row's text is its longest field
        else:
            for line in (root / AUDIT_FILE).read_text(encoding="utf-8").splitlines():
                m = re.match(rf"^#+\s+{row}\s+(.*)$", line)
                if m:
                    return m.group(1).strip()
    except OSError:
        pass
    return "(the row's text was not found)"


def classify_rows(results: List[Result], dead: List[DeadLink], extras: List[Finding]) -> Dict[str, List[str]]:
    rows: Dict[str, List[str]] = {r: [] for r in ROWS}
    for d in dead:
        rows["M-016"].append(f"`{d.page}:{d.line}` -> `{d.target}`: {d.why}")
    m170 = ("reference/lumascript/functions-structs-and-enums.md", "reference/lumascript/hooks.md",
            "reference/lumascript/values-and-memory.md", "reference/lumascript/tasks.md")
    for r in results:
        if r.outcome in ("expected", "kit-excerpt"):
            continue                                  # the errors are a mistake shown on purpose, or the module's
        for d in r.diags:
            where = f"`{r.block.page}:{md_line(r.block, d)}` {d.code} {one_line(d.message)}"
            if d.code == "S0083" and r.block.page == "reference/lumascript/detailed-rules.md":
                rows["M-115"].append(where)
            if d.code in ("S0083", "S0053") and r.block.page.startswith("reference/lumascript/"):
                rows["M-120"].append(where)
            if d.code == "S0083" and r.block.page in m170:
                rows["M-170"].append(where)
            if d.code == "S0800":
                rows["M-171"].append(where)
    for f in extras:
        rows[f.row].append(f"`{f.where}` {f.what}")
    return rows


# --------------------------------------------------------------------------------------------------------------
# Report


def one_line(s: str) -> str:
    return " ".join(s.split())


def docs_commit(docs: Path) -> str:
    """The commit the docs were read at, short, and whether docs/modding had changes not committed."""
    git = r"C:\Program Files\Git\cmd\git.exe"
    if not Path(git).is_file():
        git = "git"
    try:
        head = subprocess.run([git, "-C", str(docs), "rev-parse", "--short=9", "HEAD"], stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, text=True, check=True).stdout.strip()
        dirty = subprocess.run([git, "-C", str(docs), "status", "--porcelain", "--", "."], stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "not in a git checkout"
    return head + (", with changes not committed" if dirty else "")


def write_report(path: Path, results: List[Result], files: List[SampleFile], examples: List[ExampleResult],
                 total_links: int, dead: List[DeadLink], rows: Dict[str, List[str]], titles: Dict[str, str],
                 pages: int, seconds: float, builds: int, commit: str) -> None:
    count: Dict[str, int] = {}
    for r in results:
        count[r.outcome] = count.get(r.outcome, 0) + 1
    out: List[str] = []
    w = out.append
    w("# LumaScript doc samples: compile gate report\n")
    w("Written by `tools/doc_check/check_mod_docs.py`. Paths are relative to `docs/modding`. A line is the line "
      "in the page, so `path:line` can be opened as it is.\n")
    w(f"Docs read at commit {commit}.\n")
    w("## Summary\n")
    w("| | Count |\n|---|---|")
    w(f"| Pages scanned | {pages} |")
    w(f"| `lumascript` blocks found | {len(results)} |")
    w(f"| Compiled clean | {count.get('clean', 0)} |")
    w(f"| Broken | {count.get('broken', 0)} |")
    w(f"| Needs its mod | {count.get('needs-mod', 0)} |")
    w(f"| Excerpts of a LumaKit module | {count.get('kit-excerpt', 0)} |")
    w(f"| Expected errors, shown | {count.get('expected', 0)} |")
    w(f"| Skipped | {count.get('skipped', 0)} |")
    w(f"| Sample files (`sample file:` blocks) | {len(files)}, with errors {sum(1 for f in files if f.diags)} |")
    w(f"| Relative links checked | {total_links} |")
    w(f"| Dead links | {len(dead)} |")
    w(f"| Example mods built | {len(examples)}, with errors {sum(1 for e in examples if e.diags or e.note)} |")
    w("")
    modes: Dict[str, int] = {}
    for r in results:
        for m in r.modes:
            modes[m] = modes.get(m, 0) + 1
    w("Blocks by how they were compiled (a block cut at `...` lines can count in two): "
      + ", ".join(f"{k} {v}" for k, v in sorted(modes.items())) + ".\n")
    codes: Dict[str, List] = {}
    for r in results:
        for d in r.broken_diags:
            e = codes.setdefault(d.code, [0, d.message])
            e[0] += 1
    if codes:
        w("Errors in broken blocks, by compiler code:\n")
        w("| Code | Errors | First message |\n|---|---|---|")
        for code, (n, msg) in sorted(codes.items(), key=lambda kv: (-kv[1][0], kv[0])):
            w(f"| {code} | {n} | {one_line(msg)[:110].replace('|', '/')} |")
        w("")

    w("## Audit rows\n")
    for row in ROWS:
        found = rows[row]
        w(f"### {row}: {titles[row]}\n")
        w(f"What is checked: {ROW_NOTES[row]} Findings: **{len(found)}**.\n")
        if not found:
            w("The checker finds nothing for this row.\n")
        for f in found:
            w(f"- {f}")
        w("")

    w("## Dead links\n")
    if not dead:
        w("None.\n")
    for d in dead:
        w(f"- `{d.page}:{d.line}` -> `{d.target}`: {d.why}")
    w("")

    w("## Broken blocks\n")
    w("Each line is the error's own line in the page; the block opens at the fence line given.\n")
    broken = [r for r in results if r.outcome == "broken"]
    if not broken:
        w("None.\n")
    page = None
    for r in broken:
        b = r.block
        if b.page != page:
            page = b.page
            w(f"\n### {page}\n")
        for d in r.broken_diags:
            w(f"- `{b.page}:{md_line(b, d)}` {d.code} {one_line(d.message)} (block at line {b.line}, "
              f"{'+'.join(r.modes)}, column {d.col})")
    w("")

    w("### Sample files\n")
    w("Errors of the files the pages give their sample mods (C, headers), on the line in the page.\n")
    bad_files = [f for f in files if f.diags]
    if not bad_files:
        w("None.\n")
    for f in bad_files:
        for d in f.diags:
            w(f"- `{f.page}:{f.line + d.line}` {d.code} {one_line(d.message)} (`{f.path}`, block at line {f.line}, "
              f"column {d.col})")
    w("")

    w("## Excerpts of a LumaKit module\n")
    w("Blocks of a LumaKit page that show declarations of its module. Each text is a run of lines of the module's "
      "source, which LumaKit's own build compiles, so it is not compiled alone (alone it names the module's other "
      "declarations).\n")
    excerpts = [r for r in results if r.outcome == "kit-excerpt"]
    if not excerpts:
        w("None.\n")
    for r in excerpts:
        w(f"- `{r.block.page}:{r.block.line}` is in `{r.excerpt}` ({', '.join(sorted({d.code for d in r.diags}))} "
          f"alone)")
    w("")

    w("## Expected errors, shown\n")
    w("Blocks marked `<!-- sample: S0075 -->`: a mistake the page shows on purpose. Each passes because the "
      "compiler gives the marked code and no other error.\n")
    shown = [r for r in results if r.outcome == "expected"]
    if not shown:
        w("None.\n")
    for r in shown:
        w(f"- `{r.block.page}:{r.block.line}` {', '.join(r.block.expect)}")
    w("")

    w("## Needs its mod\n")
    w("Blocks whose only errors are about something the sample leaves to its mod or to another block. "
      "The reason is the compiler's own code. Where `docs/modding/examples/<page name>` exists it was built whole "
      "(see Example mods).\n")
    example_state = {e.path: e for e in examples}
    needs = [r for r in results if r.outcome == "needs-mod"]
    if not needs:
        w("None.\n")
    reasons: Dict[str, List] = {}
    for r in needs:
        for why in {d.needs_reason() for d in r.diags}:
            e = reasons.setdefault(why, [0, set()])
            e[0] += 1
            e[1].update(d.code for d in r.diags if d.needs_reason() == why)
    for why, (n, codes) in sorted(reasons.items(), key=lambda kv: (-kv[1][0], kv[0])):
        w(f"- {n} blocks, {', '.join(sorted(codes))}: {why}")
    w("")
    for r in needs:
        b = r.block
        stem = Path(b.page).stem
        ex = example_state.get(f"examples/{stem}") if b.page.startswith("tutorials/") else None
        tail = ""
        if ex:
            tail = " (example mod built clean)" if not (ex.diags or ex.note) else f" (example mod has {len(ex.diags)} errors)"
        names = sorted({d.code for d in r.diags})
        w(f"- `{b.page}:{b.line}` {', '.join(names)}{tail}")
    w("")

    w("## Example mods\n")
    for e in examples:
        if e.diags or e.note:
            w(f"### {e.path}\n")
            for d in e.diags:
                w(f"- `{d.file}:{d.line}:{d.col}` {d.code} {one_line(d.message)}")
            if e.note:
                w(f"- {e.note}")
            w("")
        else:
            w(f"- `{e.path}`: built clean")
    w("")

    w("## Skipped\n")
    skipped = [r for r in results if r.outcome == "skipped"]
    if not skipped:
        w("None.\n")
    for r in skipped:
        w(f"- `{r.block.page}:{r.block.line}`: {r.block.skip_reason}")
    w("")
    w(f"Runtime {seconds:.0f} s, {builds} builds.\n")
    path.write_text("\n".join(out), encoding="utf-8", newline="\n")


# --------------------------------------------------------------------------------------------------------------


def main() -> int:
    ap = argparse.ArgumentParser(description="Compile the LumaScript samples of docs/modding and check its links.")
    ap.add_argument("--docs", default=DEFAULT_DOCS, help="the docs/modding folder")
    ap.add_argument("--lumalink", default=DEFAULT_LUMALINK, help="the lumalink executable")
    ap.add_argument("--names", default=DEFAULT_NAMES, help="the game's self-description folder")
    ap.add_argument("--sdk", default=DEFAULT_SDK, help="the folder with luma.h (and every luma_*.h)")
    ap.add_argument("--kit", default=DEFAULT_KIT, help="the lumakit folder (copied, never changed)")
    ap.add_argument("--work", default=DEFAULT_WORK, help="the scratch folder")
    ap.add_argument("--platform", default=DEFAULT_PLATFORM, help="the platform to build for")
    ap.add_argument("--report", default=str(HERE / "doc_errors_report.md"), help="where to write the report")
    ap.add_argument("--no-examples", action="store_true", help="do not build the example mods")
    args = ap.parse_args()

    started = time.time()
    docs, work = Path(args.docs), Path(args.work)
    if not docs.is_dir() or not Path(args.lumalink).is_file():
        print("the docs folder or lumalink is missing", file=sys.stderr)
        return 2
    if not (Path(args.names) / "luma_functions.json").is_file():
        print(f"{args.names} is no self-description folder: give --names or LUMA_NAMES (a target's luma folder, as "
              "installer/payload.py stage-target lays it out, or an installed Nebula's)", file=sys.stderr)
        return 2
    work.mkdir(parents=True, exist_ok=True)

    cc = Compiler(args.lumalink, args.names, args.sdk, args.kit, work, args.platform)
    cc.prepare_kit()
    prefixes, shared = cc.services()
    src = Sources(prefixes, module_aliases(Path(args.kit), prefixes), shared, cc.functions())
    blocks, files = extract_blocks(docs)
    pages = len(list(docs.rglob("*.md")))

    # A library example is built first and put with LumaKit in the build's mods folder, where the pages' blocks and
    # the examples that need it find it, as a modder's build finds an installed library.
    examples: List[ExampleResult] = []
    found = find_examples(docs)
    libraries = [f for f in found if is_library(f)]
    for f in libraries:
        examples.append(build_example(cc, docs, f))
        built = cc.work / "examples" / f.relative_to(docs).as_posix().replace("/", "__")
        installed = cc.mods / mod_id(f)
        shutil.rmtree(installed, ignore_errors=True)
        shutil.copytree(built, installed)
    results = compile_blocks(blocks, files, cc, src)

    if not args.no_examples:
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            examples += list(pool.map(lambda f: build_example(cc, docs, f), [f for f in found if f not in libraries]))

    total_links, dead = check_links(docs)
    extras = check_service_pages(docs, Path(args.sdk), cc.functions()) + check_inline_code(docs)
    rows = classify_rows(results, dead, extras)
    titles = {r: row_title(docs.parent.parent, r) for r in ROWS}
    write_report(Path(args.report), results, files, examples, total_links, dead, rows, titles, pages,
                 time.time() - started, cc.builds, docs_commit(docs))

    n = lambda o: sum(1 for r in results if r.outcome == o)
    bad_examples = sum(1 for e in examples if e.diags or e.note)
    bad_files = sum(1 for f in files if f.diags)
    print(f"blocks {len(results)}: clean {n('clean')}, broken {n('broken')}, needs its mod {n('needs-mod')}, "
          f"kit excerpts {n('kit-excerpt')}, expected errors {n('expected')}, skipped {n('skipped')}; "
          f"sample files {len(files)}, with errors {bad_files}; dead links {len(dead)} of {total_links}; "
          f"example mods with errors {bad_examples} of {len(examples)}")
    print("rows: " + ", ".join(f"{r} {len(rows[r])}" for r in ROWS))
    print(f"report: {args.report} ({time.time() - started:.0f} s, {cc.builds} builds)")
    return 1 if (n("broken") or bad_files or dead or bad_examples) else 0


if __name__ == "__main__":
    sys.exit(main())
