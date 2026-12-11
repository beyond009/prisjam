"""ChordNet from chordnet_ismir_naive.py (music-x-lab, MIT), inference only."""
import torch
import torch.nn as nn
import torch.nn.functional as F

SHIFT_HIGH, SHIFT_STEP, SPEC_DIM = 6, 3, 252
TRIAD, SEVENTH, NINTH, ELEVENTH, THIRTEENTH = 6, 3, 3, 2, 2
BASS_SLICE_BEGIN = TRIAD * 12 + 1


class CNNFeatureExtractor(nn.Module):
    def __init__(self):
        super().__init__()
        c1, c2, c3, c4 = 16, 32, 64, 80
        conv = lambda i, o, p=(1, 1): nn.Conv2d(i, o, (3, 3), padding=p)  # noqa: E731
        self.conv1a, self.norm1a = conv(1, c1), nn.InstanceNorm2d(c1)
        self.conv1b, self.norm1b = conv(c1, c1), nn.InstanceNorm2d(c1)
        self.conv1c, self.norm1c = conv(c1, c1), nn.InstanceNorm2d(c1)
        self.pool1 = nn.MaxPool2d((1, 3))
        self.conv2a, self.norm2a = conv(c1, c2), nn.InstanceNorm2d(c2)
        self.conv2b, self.norm2b = conv(c2, c2), nn.InstanceNorm2d(c2)
        self.conv2c, self.norm2c = conv(c2, c2), nn.InstanceNorm2d(c2)
        self.pool2 = nn.MaxPool2d((1, 3))
        self.conv3a, self.norm3a = conv(c2, c3), nn.InstanceNorm2d(c3)
        self.conv3b, self.norm3b = conv(c3, c3), nn.InstanceNorm2d(c3)
        self.pool3 = nn.MaxPool2d((1, 4))
        self.conv4a, self.norm4a = conv(c3, c4, (1, 0)), nn.InstanceNorm2d(c4)
        self.conv4b, self.norm4b = conv(c4, c4, (1, 0)), nn.InstanceNorm2d(c4)
        self.output_size = 3 * c4

    def forward(self, x):
        b, t = x.shape[0], x.shape[1]
        x = x.view((b, 1, t, SPEC_DIM))
        for n in ("1a", "1b", "1c"):
            x = F.selu(getattr(self, "norm" + n)(getattr(self, "conv" + n)(x)))
        x = self.pool1(x)
        for n in ("2a", "2b", "2c"):
            x = F.selu(getattr(self, "norm" + n)(getattr(self, "conv" + n)(x)))
        x = self.pool2(x)
        for n in ("3a", "3b"):
            x = F.selu(getattr(self, "norm" + n)(getattr(self, "conv" + n)(x)))
        x = self.pool3(x)
        for n in ("4a", "4b"):
            x = F.selu(getattr(self, "norm" + n)(getattr(self, "conv" + n)(x)))
        return x.transpose(1, 2).contiguous().view((b, t, self.output_size))


class ChordNet(nn.Module):
    def __init__(self):
        super().__init__()
        self.audio_feature_block = CNNFeatureExtractor()
        self.condition_linear = nn.Linear(self.audio_feature_block.output_size + 12 + TRIAD + 12, 128)  # unused, kept for the state dict
        self.hidden_dim1 = 192
        self.lstm1 = nn.LSTM(input_size=self.audio_feature_block.output_size, hidden_size=96, num_layers=1,
                             bidirectional=True, batch_first=True)
        out1 = TRIAD * 12 + 2 + 12
        out2 = SEVENTH + NINTH + ELEVENTH + THIRTEENTH + 4
        self.final_fc1 = nn.Linear(self.hidden_dim1, out1 + out2)

    def forward(self, x):
        """x: (1, T, 252) CQT magnitudes. Returns the six heads' logits, each (T, n)."""
        x = self.audio_feature_block(x)
        x = self.lstm1(x)[0][0]  # zero initial state, as the original's init_hidden
        x = self.final_fc1(x)
        b = BASS_SLICE_BEGIN + 12 + 1
        s7 = b + SEVENTH + 1
        s9 = s7 + NINTH + 1
        s11 = s9 + ELEVENTH + 1
        s13 = s11 + THIRTEENTH + 1
        return x[:, :BASS_SLICE_BEGIN], x[:, BASS_SLICE_BEGIN:b], x[:, b:s7], x[:, s7:s9], x[:, s9:s11], x[:, s11:s13]


def load(path):
    net = ChordNet()
    state = torch.load(path, map_location="cpu", weights_only=True)["net"]
    net.load_state_dict(state)
    return net.eval()
