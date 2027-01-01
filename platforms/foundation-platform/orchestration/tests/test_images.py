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
import rust_sources  # noqa: E402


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
                    mock.patch.object(sys, "argv", ["images.py", "check", f"{folder}/images.json"]):
                images.main()
                self.assertEqual(sorted(json.loads(pathlib.Path(folder, "images.json").read_text(encoding="utf-8"))), built)

    def test_the_walks_take_every_image_between_them_and_the_members_all_of_their_stack(self) -> None:
        self.assertEqual(set(images.WALKS["members"]) | set(images.WALKS["lanes"]), set(images.IMAGES) - images.ON_X86)
        compose = (images.ROOT / "e2e/compose.yml").read_text(encoding="utf-8")
        ours = {name for name in re.findall(r"image: e2e-([\w-]+):local", compose)} - {"db", "zitadel", "zitadel-login"}
        self.assertEqual(ours, set(images.WALKS["members"]))

    def test_a_pass_is_of_all_a_walk_reads_and_of_nothing_the_other_walk_alone_does(self) -> None:
        script = (images.ROOT / "e2e/run.sh").read_text(encoding="utf-8")
        at = {"root": "."}
        for name, parent, rest in re.findall(r'\b(\w+)="\$(\w+)/([\w/-]+)"', script.split("contract()")[0]):
            at[name] = f"{at[parent]}/{rest}"
        named = {str(pathlib.PurePosixPath(at[name], rest)) for name, rest in re.findall(
            rf'\$({"|".join(at)})"?/(\{{[\w,-]+\}}[\w./-]*|[\w./-]+)', script.split("contract()", 1)[1])}
        read = {path for each in named for path in inputs.files_under(each, images.ROOT)}
        counted = {path for each in images.WALK_READS for path in inputs.files_under(each, images.ROOT)}
        self.assertGreater(len(read), 20)
        self.assertEqual(read - counted, set())
        for walk, others in (("members", "e2e/lanes/run.py"), ("lanes", "e2e/scale.spec.ts")):
            self.assertTrue(images.ANOTHERS[walk].match(others))
            self.assertFalse(images.ANOTHERS[walk].match("e2e/run.sh"))

    def test_only_a_pass_our_own_branches_kept_is_one(self) -> None:
        def kept(expired: bool, head: int) -> str:
            return json.dumps({"artifacts": [{"expired": expired, "workflow_run": {"repository_id": 1, "head_repository_id": head}}]})

        for code, said, passed in ((0, kept(False, 1), True), (0, kept(True, 1), False), (0, kept(False, 2), False),
                                   (0, '{"artifacts": []}', False), (1, "", False)):
            with self.subTest(said), mock.patch.object(images, "walked_as", return_value="walked"), \
                    mock.patch.object(images.subprocess, "run", return_value=mock.Mock(returncode=code, stdout=said, stderr="")):
                self.assertEqual(images.walked("lanes"), passed)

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


class AProgramIsBuiltForItsOwnChangesAlone(unittest.TestCase):
    """The servers are one build and the lanes another (docker-bake.json), and each reads its own programs' crates."""
    SERVERS, LANES = ("data-api", "listing-api", "member-api", "runtime"), ("code-location",)

    @classmethod
    def setUpClass(cls) -> None:
        targets = {target: set().union(*images.sources(target)) for name in cls.SERVERS + cls.LANES for target in images.under(name)}
        cls.read = {name: set().union(*map(targets.get, images.under(name))) for name in cls.SERVERS + cls.LANES}

    def setUp(self) -> None:
        self.addCleanup(ATagIsWhatTheImageIsMadeOf.forget)

    def moved_by(self, path: str) -> set[str]:
        """The servers and the lanes a change to `path` bakes."""
        return {name for name, paths in self.read.items() if any(path == each or path.startswith(f"{each}/") for each in paths)}

    def test_a_lanes_own_code_bakes_no_server_and_a_servers_own_no_lane(self) -> None:
        platform = "platforms/foundation-platform"
        for path in ("crates/publisher/foundation-publisher-silver/src/lib.rs", "crates/collect/src/lib.rs",
                     "services/foundation-outbox-publisher/src/main.rs", "orchestration/foundation_dagster/collect_lane.py"):
            with self.subTest(path=path):
                self.assertEqual(self.moved_by(f"{platform}/{path}"), {*self.LANES})
        [migration, *_] = sorted(path.name for path in (aws_stack.PLATFORM / "migrations").iterdir())
        for path in ("services/foundation-api/src/lib.rs", "services/foundation-data-api/src/lib.rs",
                     "services/foundation-member-api/src/lib.rs", f"migrations/{migration}"):
            with self.subTest(path=path):
                self.assertEqual(self.moved_by(f"{platform}/{path}"), {*self.SERVERS})

    def test_the_lanes_build_one_servers_library_alone(self) -> None:
        # The one-time import of the old site's listings keeps them by the listing server's own rules, so that server's code
        # bakes the lanes too until the import is done and gone.
        [build] = [images.BAKE["target"]["publisher"]["args"]["PACKAGES"]]
        services = {path.rsplit("/", 1)[1] for path in rust_sources.needed(build.split()) if "/services/" in path}
        self.assertEqual(services, {"foundation-outbox-publisher", "foundation-listing-api"})

    def test_the_compiler_is_given_what_the_name_reads(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            root, out = pathlib.Path(folder), pathlib.Path(folder) / "out"
            for name, text in {
                "Cargo.toml": '[workspace]\nmembers = ["a", "b", "c"]\n[workspace.dependencies]\nb = { path = "b" }\nserde = "1"\n',
                "Cargo.lock": "", "rows/one.sql": "select 1", "rows/two.sql": "select 2",
                "a/Cargo.toml": '[package]\nname = "a"\n[dependencies]\nb = { workspace = true }\nserde = { workspace = true }\n'
                                '[dev-dependencies]\nc = { path = "../c" }\n',
                "a/src/main.rs": "fn main() {}", "b/Cargo.toml": '[package]\nname = "b"\n',
                "b/src/lib.rs": 'const ROWS: &str = include_str!("../../rows/one.sql");\n#[cfg(test)]\nmod tests {\n'
                                '    const TWO: &str = include_str!("../../rows/two.sql");\n}\n',
                "c/Cargo.toml": '[package]\nname = "c"\n', "c/src/lib.rs": "pub fn c() {}",
            }.items():
                path = root / rust_sources.WORKSPACE / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
            subprocess.run(["git", "init", "-q", str(root)], check=True)
            subprocess.run(["git", "-C", str(root), "add", "--all"], check=True, capture_output=True)
            with mock.patch.object(inputs, "ROOT", root):
                ATagIsWhatTheImageIsMadeOf.forget()
                rust_sources.lay_out(["a"], out, lambda _: False)
            laid = {path.relative_to(out).as_posix(): path.read_text(encoding="utf-8") for path in out.rglob("*") if path.is_file()}
        self.assertEqual(sorted(laid), ["Cargo.lock", "Cargo.toml", "a/Cargo.toml", "a/src/main.rs", "b/Cargo.toml", "b/src/lib.rs",
                                        "c/Cargo.toml", "c/src/lib.rs", "rows/one.sql"])
        self.assertEqual(laid["c/src/lib.rs"], "", "a crate the program does not need is there by name alone")


if __name__ == "__main__":
    unittest.main()
