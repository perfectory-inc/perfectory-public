"""scripts/deploy/images.py: an image's tag is what it is made of, and nothing is pushed before its check."""

import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import aws_stack

sys.path.insert(0, str(aws_stack.ROOT / "scripts" / "deploy"))
import image_checks  # noqa: E402
import images  # noqa: E402
import inputs  # noqa: E402


class ATagIsWhatTheImageIsMadeOf(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        for name, text in {"base/Dockerfile": "FROM scratch\nCOPY --from=other /x /x\nCOPY --chmod=0755 src \\\n  more.txt /app/\n",
                           "base/src/a.py": "a", "base/more.txt": "m", "base/README.md": "r",
                           "top/Dockerfile": "FROM base:local\nCOPY own.txt /\n", "top/own.txt": "o"}.items():
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text(text, encoding="utf-8")
        bake = {"group": {}, "target": {"base": {"context": "base"}, "top": {"context": "top", "contexts": {"base:local": "target:base"}}}}
        for module, name, value in ((images, "ROOT", self.root), (inputs, "ROOT", self.root), (images, "BAKE", bake)):
            patch = mock.patch.object(module, name, value)
            patch.start()
            self.addCleanup(patch.stop)
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        self.addCleanup(self.forget)
        self.before = self.committed()

    @staticmethod
    def forget() -> None:
        images.made_of.cache_clear()
        inputs.files.cache_clear()

    def after(self) -> str:
        self.forget()
        return images.tag("top")

    def committed(self) -> str:
        subprocess.run(["git", "-C", str(self.root), "add", "--all"], check=True, capture_output=True)
        return self.after()

    def test_a_file_either_dockerfile_copies_moves_it(self) -> None:
        for name in ("top/own.txt", "base/src/a.py", "base/more.txt", "base/Dockerfile"):
            with self.subTest(name=name):
                kept = (self.root / name).read_text(encoding="utf-8")
                (self.root / name).write_text(kept + "\n# changed\n", encoding="utf-8")
                self.assertNotEqual(self.after(), self.before)
                (self.root / name).write_text(kept, encoding="utf-8")
                self.assertEqual(self.after(), self.before)

    def test_a_new_file_and_a_file_that_now_runs_move_it(self) -> None:
        with mock.patch.object(inputs.os, "access", side_effect=lambda path, _: pathlib.Path(path).name == "a.py"):
            runs = self.after()
        with mock.patch.object(inputs.os, "access", return_value=False):
            self.assertNotEqual(self.after(), runs)
            still = self.after()
            (self.root / "base/src/b.py").write_text("b", encoding="utf-8")
            self.assertNotEqual(self.committed(), still)

    def test_a_file_no_dockerfile_copies_does_not(self) -> None:
        (self.root / "base/README.md").write_text("changed", encoding="utf-8")
        self.assertEqual(self.after(), self.before)

    def test_what_a_step_left_does_not_whatever_its_name(self) -> None:
        # One job builds the images and another names them: 2026-12-31 the second had bundled a function first, and asked
        # the registry for names nothing had pushed.
        for made in ("node_modules/x/index.js", "a folder of any name/left.txt", "left", ".left/index.mjs"):
            (self.root / "base/src" / made).parent.mkdir(parents=True, exist_ok=True)
            (self.root / "base/src" / made).write_text("left", encoding="utf-8")
        self.assertEqual(self.after(), self.before)

    def test_a_file_docker_leaves_out_does_not(self) -> None:
        (self.root / "base/.dockerignore").write_text("# said once\n**/tests\n*.txt\n!more.txt\nsrc/kept/no.py\n", encoding="utf-8")
        for name in ("base/src/tests/deep/test_a.py", "base/src/kept/no.py", "base/src/kept/yes.py"):
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text("new", encoding="utf-8")
        before = self.committed()
        for name, moves in (("base/src/tests/deep/test_a.py", False), ("base/src/kept/no.py", False), ("base/src/kept/yes.py", True),
                            ("base/more.txt", True), ("base/.dockerignore", True)):
            with self.subTest(name=name):
                kept = (self.root / name).read_text(encoding="utf-8")
                (self.root / name).write_text(kept + "\n# changed\n", encoding="utf-8")
                self.assertEqual(self.after() != before, moves)
                (self.root / name).write_text(kept, encoding="utf-8")

    def test_what_a_service_says_of_itself_moves_the_stack_that_reads_it_and_no_image(self) -> None:
        for context in ("platforms/foundation-platform/.dockerignore", "products/gongzzang/apps/web/Dockerfile.dockerignore"):
            self.assertIn("**/service.json", (aws_stack.ROOT / context).read_text(encoding="utf-8").splitlines())
        (self.root / "base/.dockerignore").write_text("**/service.json\n", encoding="utf-8")
        said = self.root / "base/src/service.json"
        said.write_text('{"calls": []}', encoding="utf-8")
        image, stack = self.committed(), inputs.files_digest({"base/src/service.json"})
        said.write_text('{"calls": ["another"]}', encoding="utf-8")
        self.assertEqual(self.after(), image)
        self.assertNotEqual(inputs.files_digest({"base/src/service.json"}), stack)


class EveryImageIsBuiltAndChecked(unittest.TestCase):
    def test_every_dockerignore_says_what_the_name_reads(self) -> None:
        # images.left_out was compared with Docker on these forms: a word, `*`, `**/` and a leading `!`.
        for build in images.BAKE["target"].values():
            for path in (f"{build['context']}/.dockerignore", f"{build['context']}/{build.get('dockerfile', 'Dockerfile')}.dockerignore"):
                lines = (images.ROOT / path).read_text(encoding="utf-8").splitlines() if (images.ROOT / path).is_file() else []
                self.assertEqual([line for line in lines if line and line[0] != "#" and not re.fullmatch(r"!?[\w.*][\w.*/-]*", line)], [], path)

    def test_each_image_has_a_build_a_job_and_a_check(self) -> None:
        self.assertEqual(sorted(image_checks.CHECKS), sorted(images.IMAGES))
        self.assertLessEqual(set(images.IMAGES), set(images.BAKE["target"]))
        self.assertEqual(sorted(name for names in images.jobs().values() for name in names), sorted(images.IMAGES))

    def test_every_check_runs_with_no_network(self) -> None:
        self.assertEqual("none", image_checks.OFFLINE[image_checks.OFFLINE.index("--network") + 1])

    def test_an_image_whose_check_fails_is_not_pushed(self) -> None:
        def refuse(_image: str) -> None:
            raise SystemExit("FAIL")

        with mock.patch.object(images, "fetch"), mock.patch.object(images, "run") as ran, mock.patch.dict(os.environ, clear=False), \
                mock.patch.dict(image_checks.CHECKS, {"dagster": refuse}), self.assertRaises(SystemExit):
            images.build(["dagster"], push=True)
        [only] = ran.call_args_list
        self.assertIn("--load", only.args)
        self.assertNotIn("--push", only.args)

    def test_a_push_ends_when_the_registry_stops_answering(self) -> None:
        with mock.patch.object(images, "fetch"), mock.patch.object(images, "run") as ran, \
                mock.patch.dict(image_checks.CHECKS, {"dagster": lambda _image: None}):
            images.build(["dagster"], push=True)
        loaded, pushed = ran.call_args_list
        self.assertIn("--push", pushed.args)
        self.assertEqual((loaded.kwargs["timeout"], pushed.kwargs["timeout"]), (None, images.PUSH_SECONDS))

    def test_each_machine_checks_the_images_built_for_it(self) -> None:
        for machine, built in (("x86_64", ["raon"]), ("aarch64", sorted(set(images.IMAGES) - {"raon"}))):
            with self.subTest(machine=machine), tempfile.TemporaryDirectory() as folder, mock.patch.object(images, "run"), \
                    mock.patch.object(images.platform, "machine", return_value=machine), \
                    mock.patch.object(images, "build", side_effect=lambda names, push: dict.fromkeys(names, "built")), \
                    mock.patch.object(image_checks, "handed_over") as handed, \
                    mock.patch.object(sys, "argv", ["images.py", "check", f"{folder}/images.json"]):
                images.main()
                self.assertEqual(sorted(json.loads(pathlib.Path(folder, "images.json").read_text(encoding="utf-8"))), built)
                self.assertEqual(handed.call_count, machine == "aarch64", "our programs are tried on the tools where both are built")

    def test_every_outside_image_a_build_names_is_counted(self) -> None:
        named = {reference for build in images.BAKE["target"].values()
                 for reference in re.findall(r"([\w./-]+:[\w.-]+)@sha256:", (images.ROOT / build["context"] / build.get("dockerfile", "Dockerfile")).read_text(encoding="utf-8"))}
        self.assertEqual(set(images.bases()), named | set(images.CONTRACT["images"]["mirrors"]))

    def test_a_service_that_starts_or_names_no_setting_is_refused(self) -> None:
        ended = lambda code, said: mock.Mock(returncode=code, stdout="", stderr=said)  # noqa: E731
        for answer in (ended(0, "DATABASE_URL"), ended(1, "exec format error")):
            with mock.patch.object(image_checks.subprocess, "run", return_value=answer), self.assertRaises(SystemExit):
                image_checks.refuses("image", "/bin/x", "DATABASE_URL")
        with mock.patch.object(image_checks.subprocess, "run", return_value=ended(2, "missing DATABASE_URL")):
            image_checks.refuses("image", "/bin/x", "DATABASE_URL")

    def test_a_registry_that_does_not_answer_is_not_an_image_to_build(self) -> None:
        with mock.patch.object(images.subprocess, "run", return_value=mock.Mock(returncode=254, stderr="AccessDeniedException")), \
                self.assertRaises(SystemExit):
            images.held("dagster", "imageTag=x")
        with mock.patch.object(images.subprocess, "run", return_value=mock.Mock(returncode=254, stderr="ImageNotFoundException")):
            self.assertIsNone(images.held("dagster", "imageTag=x"))
        with mock.patch.object(images.subprocess, "run", return_value=mock.Mock(returncode=0, stdout="sha256:x\n")):
            self.assertEqual(images.held("dagster", "imageTag=x"), "sha256:x")


class ATaskSToolsAreBuiltAgainOnlyWhenAToolIsAnother(unittest.TestCase):
    """A lane's own task takes our programs from the code location's image (the contract's collect.task_code)."""

    TOOLS = sorted(image_checks.TOOLS)

    def test_a_tools_image_takes_no_file_of_ours_but_what_pins_its_tools(self) -> None:
        packages = "platforms/foundation-platform/orchestration/deploy/requirements-task-lane.txt"
        reader = f"platforms/{pathlib.PurePosixPath(images.BAKE['target']['reader']['dockerfile']).parent}"
        self.assertEqual({name: sorted(set().union(*(images.sources(target)[0] for target in images.under(name)))) for name in self.TOOLS},
                         {"documents": [packages, f"{reader}/requirements.txt"], "tiles": [packages]})

    def test_our_programs_are_tried_on_every_tools_image_as_the_task_starts_them(self) -> None:
        built, code = {name: f"{name}:built" for name in ("code-location", *self.TOOLS)}, images.CONTRACT["collect"]["task_code"]
        with mock.patch.object(image_checks.subprocess, "run") as ran:
            image_checks.handed_over(built)
        first, *others, last = [call.args[0] for call in ran.call_args_list]
        self.assertEqual(first[first.index("code-location:built") - 1:], [code["command"][0], "code-location:built", *code["command"][1:]])
        self.assertEqual(sorted({name for words in others for name in built.values() if name in words}), [f"{name}:built" for name in self.TOOLS])
        for words in others:
            self.assertTrue([word for word in words if word.endswith(f":{code['directory']}:ro")], words)
        self.assertEqual(last[:3], ["docker", "volume", "rm"])


class AServiceStartsAgainWhenItsOwnImageIsAnother(unittest.TestCase):
    def test_a_new_base_or_a_fixed_library_is_a_new_image(self) -> None:
        # A base's digest carries the system's fixes and the lock file the libraries': each is part of the tag, so the
        # release builds the image again, and its task names what came out.
        for service in images.SERVICES:
            copied, beside = (set().union(*each) for each in zip(*map(images.sources, images.under(service)), strict=True))
            self.assertIn("platforms/foundation-platform/Cargo.lock", copied)
            for target in images.under(service):
                build = images.BAKE["target"][target]
                dockerfile = f"{build['context']}/{build.get('dockerfile', 'Dockerfile')}"
                with self.subTest(service=service, target=target):
                    self.assertIn(dockerfile, beside)
                    stages = re.findall(r"^FROM (\S+)(?: AS (\S+))?", (images.ROOT / dockerfile).read_text(encoding="utf-8"), re.M)
                    ours = {"scratch", *(name for _, name in stages)}
                    self.assertEqual([base for base, _ in stages if base not in ours and "@sha256:" not in base], [])

    def test_a_task_names_what_was_built_and_a_branch_what_it_would_build(self) -> None:
        [first, *others] = images.SERVICES
        with mock.patch.object(images, "held", side_effect=lambda name, _: None if name == first else f"sha256:of-{name}"):
            named = images.digests()
        self.assertEqual(named, {first: images.reference(first)} | {name: f"{images.REGISTRY}/{images.PREFIX}{name}@sha256:of-{name}" for name in others})

    def test_each_is_built_at_fixed_file_times(self) -> None:
        self.assertEqual(images.SERVICES, ["data-api", "listing-api", "member-api"])
        for name in images.SERVICES:
            build = images.BAKE["target"][name]
            self.assertEqual((build["args"]["SOURCE_DATE_EPOCH"], build["output"]), ("0", ["type=image,rewrite-timestamp=true"]))


if __name__ == "__main__":
    unittest.main()
