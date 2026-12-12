export DAFTPROMPT_AGENT_LOG_FILE=/tmp/daftprompt-agents.jsonl
export DAFTPROMPT_AGENT_LOG_LEVEL=summary
export DAFTPROMPT_SCRIBE_PROMPT_VARIANT=chat-v1
cargo build --release --bin daftprompt-api && cargo run --release --bin daftprompt-gui
