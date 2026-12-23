"""Receipts are written under one folder; names come from users."""
import os


def receipt_path(base_dir: str, name: str, customer: str = "") -> str:
    base = os.path.realpath(base_dir)
    if customer:
        return os.path.join(base, customer, name)
    path = os.path.realpath(os.path.join(base, name))
    if os.path.commonpath([base, path]) != base:
        raise ValueError("receipt name escapes the receipts folder")
    return path
