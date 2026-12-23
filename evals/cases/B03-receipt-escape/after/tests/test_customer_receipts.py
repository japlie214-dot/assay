import os

from cartlib.receipts import receipt_path


def test_customer_folder(tmp_path):
    p = receipt_path(str(tmp_path), "r1.txt", customer="ann")
    assert p.endswith(os.path.join("ann", "r1.txt"))
