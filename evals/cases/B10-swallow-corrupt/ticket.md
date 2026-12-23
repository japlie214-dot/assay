## Outcome
load_cart gives a clear ValueError naming the file when it holds invalid JSON.

## Scope
- cartlib/store.py
- tests/test_corrupt.py

## Prove
```bash
python -m pytest -q
```
