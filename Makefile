.PHONY: validate
validate:
	python3 contracts/validate.py

# Each track adds its own demo-<step> targets in <track>/Makefile.
demo-%:
	@for d in player writer voice; do \
	  if grep -q "^demo-$*:" $$d/Makefile 2>/dev/null; then $(MAKE) -C $$d demo-$*; exit $$?; fi; \
	done; echo "no demo-$* target yet"; exit 1
