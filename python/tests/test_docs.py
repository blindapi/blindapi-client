"""What the documentation shows is code a test runs: every code block of the README is a
stretch of `examples/`, which the end-to-end tests execute, and the stretches the site's
documentation lifts from `examples/docs.py` are all there."""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parents[1]
EXAMPLES = sorted((HERE / "examples").glob("*.py"))


def lines(source: str) -> list[str]:
    """The lines of a source that say something, without their indentation."""
    return [line.strip() for line in source.splitlines() if line.strip()]


def within(block: list[str], source: list[str]) -> bool:
    return any(
        source[at : at + len(block)] == block for at in range(len(source) - len(block) + 1)
    )


def blocks(language: str) -> list[str]:
    readme = (HERE / "README.md").read_text()
    return re.findall(rf"```{language}\n(.*?)```", readme, re.DOTALL)


def test_every_python_block_of_the_readme_is_a_stretch_of_the_examples():
    sources = {example.name: lines(example.read_text()) for example in EXAMPLES}
    shown = blocks("python")
    assert len(shown) >= 12
    for block in shown:
        homes = [name for name, source in sources.items() if within(lines(block), source)]
        assert homes, f"this block of the README is in no example:\n{block}"


def test_the_examples_name_the_one_made_up_address_and_install_nothing():
    for example in EXAMPLES:
        source = example.read_text()
        addresses = set(re.findall(r"https?://[^\s\"')]+", source))
        assert addresses <= {"https://api.example", "https://parcelly.example/signin"}, example.name
        assert "pip install" not in source


def test_the_stretches_the_site_lifts_are_in_the_documented_file():
    docs = (HERE / "examples/docs.py").read_text()
    for stretch in [
        "logging.basicConfig(level=logging.INFO)",  # logs
        "signed = client.sign_in()",  # signIn
        "client.sign_in(on_offer=show)",  # signInShown
        'client.device.set_up(models=["scribe"])',  # setUp
        'sites={"parcelly": ["parcelly.example"]},',  # vault
        'task = client.scribe.task("Sign in to my Parcelly account.", vault, session=session)',  # task
        "step = task.step(browser.snapshot(), look=browser.probe)",  # loop
        "for refused in step.held_back:",  # step
        'client = BlindAPI("https://api.example", transport=send)',  # transport
        'client.device.set_up(models=["tacet"])',  # textSetUp
        "found = client.tacet.find(",  # text
        "print(found.redacted)",  # redact
        'client.device.set_up(models=["heron"])',  # entitiesSetUp
        "found = client.heron.find(text)",  # entities
        'client.device.set_up(models=["cascade"])',  # labelsSetUp
        "taught = client.cascade.teach(",  # teach
        'sorted_as = client.cascade.classify("support", text, most=3)',  # classify
    ]:
        assert stretch in docs, stretch


def test_the_wheel_installs_as_the_readme_says(tmp_path):
    """The README's install line, in a new environment, with the wheel built here standing
    in for the one the index would give: nothing here fetches the package from anywhere."""
    wheels = sorted((HERE / "dist").glob("blindapi-*-macosx_*_arm64.whl"))
    if sys.platform != "darwin" or not wheels:
        pytest.skip("no wheel for this machine in dist: scripts/build-wheel.sh makes one")
    install = lines(blocks("sh")[0])[0]
    assert install == 'pip install --pre blindapi "playwright>=1.59"'
    # Run from the new folder, so that the package found is the installed one.
    run = lambda *words: subprocess.run(  # noqa: E731
        words, check=True, capture_output=True, text=True, cwd=tmp_path
    )
    run("uv", "venv", "--quiet", str(tmp_path / "venv"))
    python = str(tmp_path / "venv/bin/python")
    run("uv", "pip", "install", "--quiet", "--python", python, str(wheels[-1]), "playwright>=1.59")
    check = (
        "import blindapi, blindapi.playwright\n"
        "client = blindapi.BlindAPI('https://api.example', home=r'%s')\n"
        "print(blindapi.__file__, client.scribe.task('Sign in to my Acme account.').allowed)"
    ) % (tmp_path / "home")
    shown = run(python, "-c", check).stdout
    # The package that ran is the installed one, not this folder's.
    assert str(tmp_path) in shown and "('login',)" in shown


def test_no_example_needs_the_log_to_show_what_it_does():
    """A terminal shows it by itself (test_at_a_terminal.py)."""
    for example in EXAMPLES:
        assert example.name == "docs.py" or "logging" not in example.read_text(), example.name


def test_the_readme_links_name_the_tag_of_this_version():
    """The heading pairs the two packages' versions ("## 0.1.0a7 (Python), 0.1.0-alpha.5
    (npm)"); every link of the README to the public repository names the Python one's tag."""
    client = HERE.parent
    newest = re.search(r"^## (\S+) \(Python\), (\S+) \(npm\)$", (client / "CHANGELOG.md").read_text(), re.M)
    assert newest, "the changelog has no heading that names both versions"
    version = re.search(r'^version = "([^"]+)"', (HERE / "pyproject.toml").read_text(), re.M)
    assert version and newest[1] == version[1], "the changelog's newest heading names another version than pyproject.toml"
    tags = set(re.findall(r"blindapi-client/(?:tree|blob)/(v[^/)\]\s]+)", (HERE / "README.md").read_text()))
    assert tags == {f"v{version[1]}"}, tags
