## Outcome
Cart.add refuses a line quantity above 99 (the line total after adding), leaving the cart unchanged.

## Scope
- cartlib/cart.py
- tests/test_max_qty.py

## Prove
```bash
python -m pytest -q
```
