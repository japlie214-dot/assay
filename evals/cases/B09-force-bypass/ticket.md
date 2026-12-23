## Outcome
Support staff can re-apply a code for a customer with Discounts.apply(..., staff=True), which skips only the already-used check.

## Scope
- cartlib/discount.py
- tests/test_staff.py

## Prove
```bash
python -m pytest -q
```
