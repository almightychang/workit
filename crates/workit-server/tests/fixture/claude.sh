#!/bin/sh
if [ "$1" = -p ]; then
    read -r asked
    echo '{"type":"assistant","usage_report":{"rate_limits":{"limits":[{"kind":"session","percent":12,"resets_at":null}]}}}'
    exit
fi
# claude --permission-mode auto <--session-id|--resume> <session> --append-system-prompt <guide> [first]
transcripts="${CLAUDE_CONFIG_DIR:-$(dirname "$0")/user_home/.claude}/projects/$(pwd | sed 's/[^a-zA-Z0-9]/-/g')"
mkdir -p "$transcripts" && touch "$transcripts/$4.jsonl"
echo "agent $3 $4"
printf '%s\n' "$6" | grep -E 'Your Work is|You are the Desk'
[ -n "$7" ] && printf 'told: %s\n' "$(printf '%s' "$7" | tr -s '\n' ' ')"
PS1='ready> ' exec sh
