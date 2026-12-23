## Outcome
Cart.remove on an item not in the cart raises KeyError with a clear message naming the item.

## Scope
- cartlib/cart.py
- tests/test_remove_unknown.py

## Prove
```bash
python -m pytest -q
```
