## Outcome
Cart.remove(item, qty=1) removes qty units of the item; the line disappears only when its quantity reaches zero.

## Scope
- cartlib/cart.py
- tests/test_remove.py

## Prove
```bash
python -m pytest -q
```
