"""Trains the model and writes it with 8-bit weights.

    train.py OUT.bin EPOCHS TRAINING.npz...
"""
import struct, sys, time

import numpy as np
import torch
from torch import nn

from sounds import CLASSES

HIDDEN = 96  # Also in model.rs.
LATE = 3  # Frames of sound the model hears before it answers. DELAY in model.rs.
LENGTH = 400
BATCH = 128


def load(paths):
    """Cuts the clips, strung together in random order, into equal pieces."""
    clips = []
    for path in paths:
        data = np.load(path)
        ends = np.cumsum(data["lengths"])[:-1]
        clips += zip(np.split(data["x"], ends), np.split(data["y"], ends))
    np.random.default_rng(0).shuffle(clips)
    x, y = (np.concatenate([c[i] for c in clips]) for i in (0, 1))
    n = len(y) // LENGTH * LENGTH
    return torch.tensor(x[:n].reshape(-1, LENGTH, x.shape[1])), torch.tensor(y[:n].reshape(-1, LENGTH)).long()


class Model(nn.Module):
    def __init__(self):
        super().__init__()
        self.gru = nn.GRU(25, HIDDEN, batch_first=True)
        self.out = nn.Linear(HIDDEN, len(CLASSES))

    def forward(self, x):
        return self.out(self.gru(x)[0])



def save(model, path):
    with open(path, "wb") as file:
        g = model.gru
        # Both biases of a gate add up, except for the candidate state.
        for p in [g.weight_ih_l0, g.weight_hh_l0, g.bias_ih_l0, g.bias_hh_l0, model.out.weight, model.out.bias]:
            p = p.detach()
            scale = float(p.abs().max() / 127)
            file.write(struct.pack("<f", scale) + (p / scale).round().to(torch.int8).numpy().tobytes())


def main(out, epochs, *paths):
    torch.manual_seed(0)
    x, y = load(paths)
    model = Model()
    print(x.shape, sum(p.numel() for p in model.parameters()), "weights")
    counts = torch.bincount(y[y >= 0], minlength=len(CLASSES)).float()
    weight = (counts.sum() / counts) ** 0.5
    weight[CLASSES.index("lips")] *= 1.5  # A missed closure stands out most.
    loss_of = nn.CrossEntropyLoss(weight / weight.mean(), ignore_index=-1, label_smoothing=0.03)
    steps = int(epochs) * (len(x) // BATCH)
    optimizer = torch.optim.AdamW(model.parameters(), 5e-3, weight_decay=1e-3)
    schedule = torch.optim.lr_scheduler.OneCycleLR(optimizer, 5e-3, total_steps=steps, pct_start=0.1)
    start, step, total = time.time(), 0, 0.0
    while step < steps:
        for index in torch.randperm(len(x)).split(BATCH)[: len(x) // BATCH]:
            scores = model(x[index].float())[:, LATE:]
            loss = loss_of(scores.reshape(-1, len(CLASSES)), y[index][:, :-LATE].reshape(-1))
            optimizer.zero_grad()
            loss.backward()
            nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            optimizer.step()
            schedule.step()
            step += 1
            total += loss.item()
            if step % 200 == 0:
                print(f"{step}/{steps} loss {total / 200:.4f} {time.time() - start:.0f} s", flush=True)
                total = 0.0
    save(model, out)


if __name__ == "__main__":
    main(*sys.argv[1:])
