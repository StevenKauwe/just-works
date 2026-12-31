"""privacy-check.py's commit identity rule, with the real hooks and real git in made-up repositories, and how it
fetches the model, with a made-up one in a made-up home folder.

`uv` on PATH is a stand-in that runs the script with this Python, without the model's packages, and CLAUDE_CODE_REMOTE
leaves the model out. No network, and none of the machine's git settings.
"""

import contextlib
import hashlib
import importlib.util
import io
import os
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
AT = '@'  # so that no refused address is written out here
HOST = f'someone{AT}machine.local'
PERSONAL = f'someone{AT}mail.test'
NO_REPLY = '1+someone@users.noreply.github.com'


class Identity(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        top = Path(temp.name)
        self.repo, stub = top / 'repo', top / 'bin' / 'uv'
        stub.parent.mkdir()
        stub.write_text(f'#!/bin/sh\nshift 4  # run --script --locked --quiet\nexec "{sys.executable}" "$@"\n')
        stub.chmod(0o755)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith('GIT_') and k != 'EMAIL'}
        self.env |= {'PATH': f'{stub.parent}{os.pathsep}{os.environ["PATH"]}', 'GIT_CONFIG_GLOBAL': os.devnull,
                     'GIT_CONFIG_NOSYSTEM': '1', 'CLAUDE_CODE_REMOTE': 'true'}
        self.run_in(top, 'git', 'init', '--quiet', '--bare', '--initial-branch=main', 'origin.git')
        self.run_in(top, 'git', 'clone', '--quiet', 'origin.git', 'repo')
        shutil.copytree(ROOT / '.githooks', self.repo / '.githooks')
        (self.repo / 'scripts').mkdir()
        shutil.copy(ROOT / 'scripts' / 'privacy-check.py', self.repo / 'scripts')
        self.git('config', 'user.name', 'Someone')
        self.git('config', 'user.email', NO_REPLY)
        self.git('switch', '--quiet', '-c', 'main')
        # Already public when the rule arrives: made and pushed before the hooks were on.
        self.commit('old', GIT_AUTHOR_EMAIL=HOST, GIT_COMMITTER_EMAIL=HOST)
        self.git('push', '--quiet', 'origin', 'main')
        self.git('config', 'core.hooksPath', '.githooks')
        self.git('switch', '--quiet', '-c', 'topic')

    def run_in(self, folder, *command, ok=True, **env):
        done = subprocess.run(command, cwd=folder, env=self.env | env, capture_output=True, text=True,
                              stdin=subprocess.DEVNULL)
        said = done.stdout + done.stderr
        self.assertEqual(done.returncode == 0, ok, f'{command}: {said}')
        return said

    def git(self, *args, **kwargs):
        return self.run_in(self.repo, 'git', *args, **kwargs)

    def commit(self, name, *args, **kwargs):
        (self.repo / name).write_text('x\n')
        self.git('add', name)
        return self.git('commit', '--quiet', '-m', name, *args, **kwargs)

    def check(self, *args, **kwargs):
        return self.run_in(self.repo, sys.executable, 'scripts/privacy-check.py', *args, **kwargs)

    def test_a_private_address_is_refused_at_commit(self):
        for address in (HOST, PERSONAL):
            self.git('config', 'user.email', address)
            said = self.commit('a', ok=False)
            self.assertIn(f'author: {address}', said)
            self.assertIn(f'committer: {address}', said)
            self.assertIn('git config user.email ID+LOGIN@users.noreply.github.com', said)
            self.check('--identity', ok=False)

    def test_no_reply_addresses_pass(self):
        self.commit('a')
        self.commit('b', f'--author=Claude <noreply{AT}anthropic.com>')
        self.commit('c', GIT_COMMITTER_EMAIL=f'noreply{AT}github.com')
        self.commit('d', f'--author=bot <1+dependabot[bot]{AT}users.noreply.github.com>')
        self.check('--identity')
        self.check('--commits', 'origin/main')
        self.git('push', '--quiet', 'origin', 'topic')

    def test_each_role_is_checked_on_its_own(self):
        self.assertIn(f'committer: {PERSONAL}', self.commit('a', ok=False, GIT_COMMITTER_EMAIL=PERSONAL))
        said = self.commit('a', f'--author=Else <{PERSONAL}>', ok=False)
        self.assertIn(f'author: {PERSONAL}', said)
        self.assertNotIn('committer:', said)

    def test_amend_keeps_the_old_author_until_reset(self):
        self.commit('a', '--no-verify', f'--author=Else <{PERSONAL}>')
        self.assertIn(f'author: {PERSONAL}', self.git('commit', '--amend', '--no-edit', ok=False))
        self.git('commit', '--quiet', '--amend', '--no-edit', '--reset-author')
        self.check('--commits', 'origin/main')

    def test_no_identity_is_refused(self):
        self.git('config', '--unset', 'user.email')
        self.git('config', 'user.useConfigOnly', 'true')
        self.assertIn('no identity', self.check('--identity', ok=False))

    def test_a_listed_address_is_public(self):
        (self.repo / '.privacy-allow').write_text('someone@mail\\.test\n')
        self.commit('a', GIT_COMMITTER_EMAIL=PERSONAL)
        self.check('--commits', 'origin/main')

    def assert_caught_before_publishing(self):
        said = self.check('--commits', 'origin/main', ok=False)
        self.assertIn(f'author: {PERSONAL}', said)
        self.assertIn('git rebase -r origin/main', said)
        self.assertIn(f'author: {PERSONAL}', self.git('push', 'origin', 'topic', ok=False))

    def side_branch(self):
        self.git('switch', '--quiet', '-c', 'side', 'main')
        self.commit('theirs', '--no-verify', f'--author=Else <{PERSONAL}>')
        self.git('switch', '--quiet', 'topic')

    def test_cherry_pick_is_caught(self):
        self.side_branch()
        self.git('cherry-pick', 'side')
        self.assert_caught_before_publishing()

    def test_rebase_is_caught(self):
        self.side_branch()
        self.commit('mine')
        self.git('rebase', '--quiet', 'side')
        self.assert_caught_before_publishing()

    def test_merge_is_caught_and_the_suggested_repair_works(self):
        self.side_branch()
        self.commit('mine')
        self.git('merge', '--quiet', '--no-edit', 'side')
        self.assert_caught_before_publishing()
        self.git('rebase', '--quiet', '-r', 'origin/main', '--exec', 'git commit --amend --reset-author --no-edit')
        self.check('--commits', 'origin/main')
        self.git('push', '--quiet', 'origin', 'topic')

    def test_old_commits_on_the_base_are_left_alone_also_when_merged_in_or_detached(self):
        self.commit('mine')
        self.git('switch', '--quiet', 'main')
        self.commit('later', '--no-verify', GIT_COMMITTER_EMAIL=HOST)
        self.git('push', '--quiet', '--no-verify', 'origin', 'main')
        self.git('switch', '--quiet', 'topic')
        self.git('merge', '--quiet', '--no-edit', 'main')
        self.check('--commits', 'origin/main')
        self.git('push', '--quiet', 'origin', 'topic')
        self.git('switch', '--quiet', '--detach')
        self.check('--commits', 'origin/main')
        self.git('push', '--quiet', 'origin', '--delete', 'topic')

    def test_a_base_that_is_not_there_fails(self):
        self.assertIn('is not here', self.check('--commits', 'origin/gone', ok=False))


class Model(unittest.TestCase):
    PINNED = {'config.json': b'settings', 'model.safetensors': b'weights'}

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        home = Path(temp.name)
        self.opf = home / '.opf'
        spec = importlib.util.spec_from_file_location('privacy_check', ROOT / 'scripts' / 'privacy-check.py')
        self.hook = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.hook)
        self.hook.MODEL_FILES = {name: hashlib.sha256(data).hexdigest() for name, data in self.PINNED.items()}
        self.served, self.downloads = dict(self.PINNED), 0
        hub = types.SimpleNamespace(snapshot_download=self.download)
        for patch in (mock.patch.object(Path, 'home', return_value=home),
                      mock.patch.dict(sys.modules, {'huggingface_hub': hub})):
            patch.start()
            self.addCleanup(patch.stop)

    def download(self, repo, revision, local_dir, allow_patterns):
        self.assertEqual(revision, self.hook.MODEL_REVISION)
        self.downloads += 1
        self.write(Path(local_dir) / 'original', self.served)

    def write(self, folder, files):
        folder.mkdir(parents=True, exist_ok=True)
        for name, data in files.items():
            (folder / name).write_bytes(data)

    def fetch(self):
        with contextlib.redirect_stderr(io.StringIO()):
            return self.hook.model_folder()

    def assert_pinned(self, folder):
        self.assertEqual({p.name: p.read_bytes() for p in folder.iterdir()}, self.PINNED)
        self.assertEqual(list(self.opf.glob('unchecked-*')), [])

    def test_it_is_downloaded_once(self):
        self.assert_pinned(self.fetch())
        self.fetch()
        self.assertEqual(self.downloads, 1)

    def test_a_copy_opf_already_has_is_used_and_left_alone(self):
        self.write(self.opf / 'privacy_filter', self.PINNED)
        folder = self.fetch()
        self.assert_pinned(folder)
        self.assertEqual(self.downloads, 0)
        (folder / 'config.json').write_bytes(b'changed')
        self.assertEqual((self.opf / 'privacy_filter' / 'config.json').read_bytes(), b'settings')

    def test_another_copy_is_not_used(self):
        other = self.PINNED | {'model.safetensors': b'other weights'}
        self.write(self.opf / 'privacy_filter', other)
        self.assert_pinned(self.fetch())
        self.assertEqual(self.downloads, 1)
        self.assertEqual((self.opf / 'privacy_filter' / 'model.safetensors').read_bytes(), b'other weights')

    def test_a_download_that_does_not_match_is_refused_and_not_kept(self):
        for served in (self.PINNED | {'model.safetensors': b'other weights'}, {'config.json': b'settings'}):
            self.served = served
            with self.assertRaisesRegex(SystemExit, 'not the pinned one: model.safetensors'):
                self.fetch()
            self.assertEqual(list(self.opf.iterdir()), [])


if __name__ == '__main__':
    unittest.main()
