#!/bin/bash
# Keeps one issue open while the published package fails its weekly check: report.sh success|failure
set -euo pipefail
title="The published package fails on an up-to-date Arch"
number=$(gh issue list --state open --limit 100 --json number,title --jq ".[] | select(.title == \"$title\") | .number" | head -1)

if [[ $1 == failure && -z $number ]]; then
    # Assigned, so that it notifies even someone who isn't watching the repository.
    gh issue create --title "$title" --assignee "$GITHUB_REPOSITORY_OWNER" --body "The weekly check couldn't install the published package, or it doesn't start: $RUN

If a library is missing, Arch has changed its version. Publishing a new version, even without other changes, builds it again. If the check failed for another reason, such as the network, this closes by itself the next time it passes."
elif [[ $1 == failure ]]; then
    echo "Already reported in #$number"
elif [[ -n $number ]]; then
    gh issue close "$number" --comment "It works again: $RUN"
else
    echo "All is well"
fi
