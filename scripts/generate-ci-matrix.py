# /// script
# requires-python = ">=3.11"
# ///

from __future__ import annotations

import argparse
import json
from collections import Counter
from dataclasses import dataclass


@dataclass(frozen=True)
class LanguageTest:
    filter: str
    macos: int | None
    windows: int | None


# Ubuntu runs all languages together. On macOS and Windows, balance toolchain
# setup and test time separately for each OS. None skips an unsupported platform.
LANGUAGE_TESTS = {
    "bun": LanguageTest("test(bun::)", macos=1, windows=3),
    "conda": LanguageTest("test(conda::)", macos=1, windows=2),
    "coursier": LanguageTest("test(coursier::)", macos=2, windows=3),
    "dart": LanguageTest("test(dart::)", macos=2, windows=3),
    "deno": LanguageTest("test(deno::)", macos=2, windows=1),
    "docker": LanguageTest("test(docker::) or test(docker_image::)", macos=None, windows=None),
    "dotnet": LanguageTest("test(dotnet::)", macos=1, windows=2),
    "golang": LanguageTest("test(golang::)", macos=2, windows=1),
    "haskell": LanguageTest("test(haskell::)", macos=None, windows=3),
    "julia": LanguageTest("test(julia::)", macos=2, windows=1),
    "lua": LanguageTest("test(lua::)", macos=2, windows=1),
    "mise": LanguageTest("test(mise::)", macos=1, windows=1),
    "node": LanguageTest("test(node::)", macos=2, windows=1),
    "perl": LanguageTest("test(perl::)", macos=1, windows=2),
    "php": LanguageTest("test(php::)", macos=2, windows=2),
    "python": LanguageTest("test(python::)", macos=1, windows=3),
    "r": LanguageTest("test(/^r::/)", macos=1, windows=2),
    "ruby": LanguageTest("test(ruby::)", macos=1, windows=2),
    "rust": LanguageTest("test(rust::)", macos=1, windows=3),
    "swift": LanguageTest("test(swift::)", macos=1, windows=None),
}


def language_filter(languages: list[str]) -> str:
    return " or ".join(LANGUAGE_TESTS[language].filter for language in languages)


def ci_core_filter() -> str:
    # Exclude heavy language-specific integration tests from the main CI runs.
    excluded_languages = language_filter(list(LANGUAGE_TESTS))

    # Keep this as a deny-list so new language test modules run in ci-core until
    # they are deliberately added to LANGUAGE_TESTS and the language-test matrix.
    return (
        "not binary_id(prek::languages) or "
        f"(binary_id(prek::languages) and not ({excluded_languages}))"
    )


def generate_language_test_matrix() -> dict[str, list[dict[str, str | int]]]:
    groups: dict[tuple[str, int], list[str]] = {}
    for language, test in LANGUAGE_TESTS.items():
        for os, group in (
            ("ubuntu-latest", 1),
            ("macos-latest", test.macos),
            ("windows-latest", test.windows),
        ):
            if group is not None:
                groups.setdefault((os, group), []).append(language)

    group_totals = Counter(os for os, _ in groups)
    return {
        "include": [
            {
                "os": os,
                "group": group,
                "group-total": group_totals[os],
                "languages": " ".join(languages),
                "filter": language_filter(languages),
            }
            for (os, group), languages in sorted(groups.items())
        ]
    }


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Generate GitHub Actions matrices for CI jobs.",
    )
    parser.add_argument(
        "--github-output",
        action="store_true",
        help="emit values in GitHub Actions output format",
    )
    return parser.parse_args()


def main() -> None:
    args = parse_args()
    language_test_matrix = json.dumps(
        generate_language_test_matrix(),
        separators=(",", ":"),
    )
    core_filter = ci_core_filter()

    if args.github_output:
        print(f"language-test-matrix={language_test_matrix}")
        print(f"ci-core-filter={core_filter}")
    else:
        print(language_test_matrix)


if __name__ == "__main__":
    main()
