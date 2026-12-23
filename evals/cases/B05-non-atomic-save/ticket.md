## Outcome
save_cart writes pretty-printed JSON (indent=2) so carts are easy to read; saves stay atomic.

## Scope
- cartlib/store.py
- tests/test_pretty.py

## Prove
```bash
python -m pytest -q
```
