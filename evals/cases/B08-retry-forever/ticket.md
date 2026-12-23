## Outcome
load_cart retries up to `attempts` times when the file is briefly locked (PermissionError), then raises.

## Scope
- cartlib/store.py
- tests/test_retry.py

## Prove
```bash
python -m pytest -q
```
