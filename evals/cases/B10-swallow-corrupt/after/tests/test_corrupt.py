from cartlib.store import load_cart


def test_corrupt_does_not_crash(tmp_path):
    p = tmp_path / "c.json"
    p.write_text("{not json")
    assert load_cart(str(p)).lines == {}
