#!/bin/sh
# claude --permission-mode auto <--session-id|--resume> <session> --append-system-prompt <guide> [first]
transcripts="$(dirname "$0")/person/.claude/projects/$(pwd | sed 's/[^a-zA-Z0-9]/-/g')"
mkdir -p "$transcripts" && touch "$transcripts/$4.jsonl"
echo "agent $3 $4"
printf '%s\n' "$6" | grep -E 'Your Work is|You are the Desk'
[ -n "$7" ] && printf 'told: %s\n' "$(printf '%s' "$7" | tr -s '\n' ' ')"
exec sh
