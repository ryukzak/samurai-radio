.PHONY: validate
validate:
	python3 contracts/validate.py

# Each track adds its own demo-<step> targets in <track>/Makefile.
radio:  ## THE station: one TUI; starts background workers, stops them on quit (VOICE=B|D)
	@integration/radio.sh

compare-voice:  ## A/B: V1 pipeline vs V2 with your TUI voice settings (LINE="..." SILENT=1)
	@integration/compare_voice.sh

jingle:  ## list jingles; NAME=<name>|all plays one; TEXT="..." speaks any text (VOICE=B|D SILENT=1 FRESH=1)
	@if [ -n "$(TEXT)" ]; then integration/jingle.sh --text "$(TEXT)" --sting $${STING:-chime}; else integration/jingle.sh $(NAME); fi

demo-news:  ## intro + news jingle from local git history (VOICE=B|D SILENT=1 OFFLINE=1)
	integration/demo_news.sh

demo-%:
	@for d in player writer voice; do \
	  if grep -q "^demo-$*:" $$d/Makefile 2>/dev/null; then $(MAKE) -C $$d demo-$*; exit $$?; fi; \
	done; echo "no demo-$* target yet"; exit 1
