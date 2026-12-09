from pixelflow.pipeline.color import linear_to_srgb, srgb_to_linear


def test_round_trip():
    for value in (0.0, 0.02, 0.5, 1.0):
        assert abs(linear_to_srgb(srgb_to_linear(value)) - value) < 1e-9
