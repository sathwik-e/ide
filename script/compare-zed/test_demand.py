from demand import audit


def test_demand():
    sample = "[INFO] demand activate-tab 10.002 ms under_100=true"
    assert audit(sample, {"activate-tab"})[1:] == (set(), set())
    assert "palette" in audit(sample)[1]
    for case in ["100.000 ms under_100=false", "100.001 ms under_100=true", "99.000 ms under_100=false"]:
        assert audit(sample + "\ndemand activate-tab " + case)[2] == {"activate-tab"}
    assert audit("")[1]


if __name__ == "__main__":
    test_demand()
