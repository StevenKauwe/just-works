#!/usr/bin/env -S uv run --script --quiet
# /// script
# requires-python = ">=3.12"
# dependencies = ["opf @ git+https://github.com/openai/privacy-filter@f7f00ca7fb869683eb732c010299d901457f19c3"]
# ///
"""Refuse text that should not be public: secrets, personal data, private paths and names, and meta-documents.

Three layers, all local:
  1. Rules: home-folder paths, email addresses that are not no-reply, and meta-document file names and phrases
     (agent handoffs, session notes, "on this Mac").
  2. Private terms: one case-insensitive term per line in `.git/info/privacy-terms` (untracked, so the list of
     what is private never becomes public itself), such as private repository and customer names.
  3. OpenAI Privacy Filter (openai/privacy-filter, Apache-2.0, runs on this machine): names, addresses, emails,
     phone and account numbers, private URLs and dates, and secrets. On a Mac it runs on the GPU (MPS); it runs only
     on a person's own machine, never in a cloud agent session (CLAUDE_CODE_REMOTE=true), where layers 1 and 2 still
     run.

A finding that is meant to be public goes in `.privacy-allow`: one regular expression per line, matched against the
whole flagged text, case-insensitive.

  privacy-check.py --staged        the staged diff's added lines and added file names (pre-commit hook)
  privacy-check.py --message FILE  a commit message (commit-msg hook)
  privacy-check.py --tree          every tracked file, rules and private terms only (the model takes seconds per
                                   kilobyte on a CPU, far too long for a whole tree)
"""

import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

MAX_BYTES = 1_000_000
SKIP = re.compile(r'(^|/)(Cargo\.lock|package-lock\.json|LICENSE[^/]*|\.privacy-allow)$|(^|/)scripts/(licenses/|privacy-check\.py$)')
HOME_PATH = re.compile(r'(?<![\w.])(/Users/[^/\s`\'")]+|/home/[^/\s`\'")]+|[A-Za-z]:\\Users\\[^\\\s]+)')
EMAIL = re.compile(r'[\w.+-]+@[\w-]+(\.[\w-]+)+')
PUBLIC_EMAIL = re.compile(r'(noreply|no-reply)[\w.+-]*@|@users\.noreply\.github\.com$|@example\.(com|org|net)$', re.I)
META_FILE = re.compile(r'(^|/)(HANDOFF|HANDOVER|NOTES|SCRATCH|DECISIONS|SESSION)[^/]*$|(^|/)\.claude/|(^|/)notes/|\.local\.',
                       re.I)
META_PHRASE = re.compile(r'\b(on this (Mac|laptop)|in-flight code|project-thread-[a-z0-9]+|handoff from|'
                         r'decision log|brief to hand to|no push or merge|candidate branch)\b', re.I)


def git(*args):
    return subprocess.run(['git', *args], capture_output=True, text=True, check=True).stdout


def private_terms():
    path = Path(git('rev-parse', '--git-common-dir').strip()) / 'info' / 'privacy-terms'
    if not path.exists():
        return None
    terms = [t.strip() for t in path.read_text().splitlines() if t.strip() and not t.startswith('#')]
    return re.compile('|'.join(re.escape(t) for t in terms), re.I) if terms else None


def allowed():
    path = Path('.privacy-allow')
    if not path.exists():
        return []
    return [re.compile(p.strip(), re.I) for p in path.read_text().splitlines() if p.strip() and not p.startswith('#')]


def staged():
    """(path, [(line number, text)]) for each staged file's added lines."""
    out, path, line = {}, None, 0
    for raw in git('diff', '--cached', '-U0', '--no-color', '--no-ext-diff', '--diff-filter=AM').splitlines():
        if raw.startswith('+++ '):
            path = raw[6:] if raw.startswith('+++ b/') else None
            if path:
                out.setdefault(path, [])
        elif raw.startswith('@@'):
            line = int(re.match(r'@@ -\S+ \+(\d+)', raw).group(1))
        elif raw.startswith('+') and path:
            out[path].append((line, raw[1:]))
            line += 1
    return list(out.items())


def tree():
    files = []
    for path in git('ls-files', '-z').split('\0'):
        p = Path(path)
        if not path or not p.is_file() or p.stat().st_size > MAX_BYTES:
            continue
        data = p.read_bytes()
        if b'\0' in data[:8192]:
            continue
        files.append((path, list(enumerate(data.decode('utf-8', 'replace').splitlines(), 1))))
    return files


def check(files, terms, allow):
    findings = []

    def add(path, line, kind, text):
        if not any(a.fullmatch(text.strip()) for a in allow):
            findings.append((path, line, kind, text.strip()))

    for path, lines in files:
        if META_FILE.search(path):
            add(path, 0, 'meta-document', path)
        if SKIP.search(path):
            continue
        for n, text in lines:
            for m in HOME_PATH.finditer(text):
                add(path, n, 'home path', m.group(0))
            for m in EMAIL.finditer(text):
                if not PUBLIC_EMAIL.search(m.group(0)):
                    add(path, n, 'email', m.group(0))
            for m in META_PHRASE.finditer(text):
                add(path, n, 'meta-document', m.group(0))
            if terms:
                for m in terms.finditer(text):
                    add(path, n, 'private term', m.group(0))
    return findings


def model_check(files, allow):
    if os.environ.get('CLAUDE_CODE_REMOTE') == 'true':
        print('privacy-check: cloud session, so the Privacy Filter model is left to local commits', file=sys.stderr)
        return []
    import torch
    from opf import OPF

    os.environ.setdefault('OPF_MOE_TRITON', '0')  # Triton does not run on a Mac; opf turns it on for any GPU
    device = 'mps' if torch.backends.mps.is_available() else 'cpu'
    redactor = OPF(device=device, context_window_length=4096)
    findings = []
    for path, lines in files:
        if SKIP.search(path) or not lines:
            continue
        text = '\n'.join(t for _, t in lines)
        starts, pos = [], 0
        for _, t in lines:
            starts.append(pos)
            pos += len(t) + 1
        for span in redactor.redact(text).detected_spans:
            i = next(k for k in range(len(starts) - 1, -1, -1) if starts[k] <= span.start)
            if not any(a.fullmatch(span.text.strip()) for a in allow):
                findings.append((path, lines[i][0], span.label, span.text.strip()))
    return findings


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument('--staged', action='store_true')
    mode.add_argument('--message', type=Path)
    mode.add_argument('--tree', action='store_true')
    args = parser.parse_args()

    if args.staged:
        files = staged()
    elif args.message:
        body = [l for l in args.message.read_text().splitlines() if not l.startswith('#')]
        files = [('commit message', list(enumerate(body, 1)))]
    else:
        files = tree()
    terms, allow = private_terms(), allowed()
    findings = check(files, terms, allow) + ([] if args.tree else model_check(files, allow))
    if terms is None:
        print('privacy-check: no .git/info/privacy-terms, so private names are not checked', file=sys.stderr)
    if not findings:
        return 0
    for path, line, kind, text in sorted(set(findings)):
        print(f'{path}:{line}: {kind}: {text}', file=sys.stderr)
    print(f'privacy-check: {len(set(findings))} finding(s). Remove them, or add a pattern to .privacy-allow if '
          'they are meant to be public.', file=sys.stderr)
    return 1


if __name__ == '__main__':
    sys.exit(main())
