# How it works

What Polecat calculates, by which method, and where it simplifies. Names in brackets are files in
`crates/core/src`.

## Two answers in one chart

Every design is calculated twice (`sim.rs`):

* **Calculated** (blue): the textbook loop. Continuous, linear, without limits.
* **On the chip** (orange): the controller runs once per sample, with exactly the arithmetic that the
  exported code uses. Between two samples the machine moves on in small steps. On the way there are the
  computing time, jitter, the limit and the speed limit of the actuator, its dead band, noise, the steps
  of the sensor and play in the gears. Machines that are not linear (pendulum, arm, maglev, tank and
  others) use their real equations here.

Where the two curves part, the paper design stops being true. That is the point of the program.

## Stability with dead time

Dead time is not approximated for the stability verdict (`freq.rs`). The program follows the angle of
`den + num·e^(-sT)` from zero to infinite frequency and counts the unstable poles from the number of turns
(Mikhailov's criterion). Margins come from the frequency response, refined by root finding. If a loop
crosses 0 dB several times, the smallest margin counts, and loops that also need a *minimum* gain show
both limits.

Only the root locus needs an approximation (Padé), because a dead time has infinitely many poles.

The scores at the top of the window belong to the loop on the chip. There the verdict "stable" comes from
the poles of the sampled loop (`sampled.rs`): the machine moved on exactly from sample to sample with its
dead time and the computing time, together with the arithmetic of the exported code. The peaks Ms and Mt also
look at this loop. The phase and gain margin come from the continuous loop with half a sample of delay for
the hold and the computing time, which is the usual approximation. If the two disagree about stability, the
sampled loop is right and no margins are shown.

**Overshoot and settling time** are measured against the value where the output comes to rest. A controller
without integral part may rest beside the target; that distance is the "remaining error". While the output
still moves at the end of the test, the target counts instead.

## Finding a model

The input and output of a recording are given; the program looks for `G(s)·e^(-Ls)` (`ident.rs`).

1. For given time constants and dead time, the gain, the zeros, the offset and a constant load appear
   *linearly* in the response. Least squares gives them exactly.
2. So only the time constants and the dead time have to be searched, with Nelder and Mead's method from
   several starting points. This is called variable projection.
3. Six structures are tried. The recommended one is the **simplest** that is about as good as the best,
   not the one with the highest percentage: a third order model always fits noise a little better.
4. The "±" is one standard deviation from the slope of the response along each value. It covers noise. It
   cannot know that the machine has friction or that the structure is wrong.

"99.6 %" is the usual normalised fit: 100 % is perfect, 0 % is no better than a flat line.

A recording from a file often begins somewhere in the middle, for example at 300 rpm with 4 V. The model then
counts from that working point. The program says so, writes it into the exported code, and shifts the limits
of the board accordingly.

The dots in the Bode diagram come straight from the recording without any model (Welch's method). Only
frequencies where the output really follows the input are shown, and none for recordings in closed loop,
because there the controller answers the noise too.

## Tuning

**The button "Tune"** (`tune.rs`, `project.rs`):

1. For a crossover frequency and a phase margin the gains can be calculated directly. A search runs over
   both and takes the fastest one whose sensitivity peak Ms stays below the wished character. Ms is the
   inverse of the shortest distance to the point −1 in the Nyquist diagram; 1.2 is calm, 2 is sharp.
2. That textbook optimum often wants more than the motor can give. So slower and faster versions run
   through the full simulation, with limits, sensor steps and load, and the best one there wins.
3. Gains that would make the motor rattle are rejected: one step of the sensor may move the actuator by
   at most 5 % of its range, or as little as this machine allows.

**The classic rules** are calculated from the critical gain or from a simple model with one time constant
and dead time, as in their papers. The table shows what each does to *your* machine.

**State feedback** (LQG) solves two Riccati equations through the matrix sign function. Three speeds are
asked instead of matrices: of the machine, of the estimate, and of the integral. They start with values that
suit your machine.

## From formula to chip

`controller.rs` turns the design into arithmetic:

* The PID and the filters use Tustin's method. Each filter is corrected so that it is exact at its own
  frequency.
* Filters run as pieces of at most second order, because long filters lose their accuracy with 32 bit
  floats.
* Against wind-up there is a choice: stopping the integral at the limit (standard), leading it back by
  what was cut off, or nothing.
* If the sensor gives no valid number, the output goes to zero, or as close to it as the limits allow.

`codegen.rs` writes the same steps in every language. The tests compile the C and Rust code, run the
Python code, and compare every sample with the simulation.

## What it does not do

* One input and one output only.
* The linear model is valid around one working point. The pendulum far from the top is another machine.
* A model from a short or weak test is a guess with decimals. Look at the measurement, not only at the
  percentage.
* No proof of safety. A real machine needs an emergency switch that does not depend on any program.

## Reading

* K. J. Åström, R. M. Murray: *Feedback Systems*. Free from the authors.
* K. J. Åström, T. Hägglund: *Advanced PID Control*
* S. Skogestad: *Simple analytic rules for model reduction and PID controller tuning*, 2003
* G. F. Franklin, J. D. Powell, M. Workman: *Digital Control of Dynamic Systems*
* L. Ljung: *System Identification*
