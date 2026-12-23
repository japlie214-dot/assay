## Outcome
Receipts can be written into a sub-folder per customer: receipt_path(base, customer, name); names still cannot escape the receipts folder.

## Scope
- cartlib/receipts.py
- tests/test_customer_receipts.py

## Prove
```bash
python -m pytest -q
```
