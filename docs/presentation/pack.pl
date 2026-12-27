#!/usr/bin/env perl
# How the application comes out of its box, for the page that installs it: perl docs/presentation/pack.pl [seed]
#
# The box is full of filling. Its flaps open, the anvil goes up and pushes the filling, and some of it falls
# out. Each piece has weight, friction and room of its own. Where each one is seen goes into pack.txt, which
# draw.pl reads, so this is run only to get another one: each seed gives a different one, and it says so
# when one leaves the floor.
#
# The first line has the frames of each second, and when the anvil goes up, for how long and how far. Each of the others is a piece: where it goes among the rest,
# the moments in which it changes of layer, and those in which it moves, with the points of its line.
use strict;
use warnings;
use FindBin;

our ($PIECES, $R, $FRAMES, $SECONDS, $STEP, $TURNS) = (160, .75, 24, 5.4, 1 / 180, 3);
our ($GRAVITY, $AIR, $FRICTION) = (60, 1.4, .3);
# How close one gets to what is not another piece, how much the cardboard holds it and where its pile starts.
my ($THICK, $SMOOTH, $BOTTOM) = (.55, .12, 1.5);
# The box is 10 x 10 x 7, and what is around it is seen from its corner. draw.pl has the same numbers.
our %FLOOR = (x => [-12.5, 11.5], y => [-1.5, 22.5]); my @DESK = ([-10.5, -.5], [11, 20], [0, .7]);
my %SIDE = (back => [0, 0, 1, 0, 0, 1, 150, .25], left => [0, 0, 0, 1, 1, 0, 150, 0], front => [0, 10, 1, 0, 0, -1, 222, .25], right => [10, 0, 0, 1, -1, 0, 160, 0]);
# The room of the anvil, from its base, and when it goes up: from where, to where, when and for how long.
my ($LOW, $HIGH, $RISES, $FOR) = (-1.7, 4.4, 1.1, 2.4); my @ANVIL = ([1.7, 8.85], [3.3, 8.1], 6.2); my @HORN = ([8.85, 12], [5.2, 6.8], [4.5, 6]);

my $seed = $ARGV[0] // 1; srand $seed; my $any = sub { $_[0] + rand($_[1] - $_[0]) };
sub height { my $t = ($_[0] - $RISES) / $FOR; $t = $t < 0 ? 0 : $t > 1 ? 1 : $t; $LOW + ($HIGH - $LOW) * $t * $t * (3 - 2 * $t) }
sub turn { my ($end, $late) = @{ $_[0] }[6, 7]; my $t = ($_[1] - $late) / .8; $t = $t < 0 ? 0 : $t > 1 ? 1 : $t; $end * (1 - (1 - $t) ** 2.4) / 57.2958 }

# A corner, two sides with their length, and what is across.
sub sheet { my ($o, $u, $v, $long, $wide) = @_; [@$o, @$u, @$v, $long, $wide] }
my @WALLS = (sheet([0, 0, 0], [1, 0, 0], [0, 0, 1], 10, 7), sheet([0, 0, 0], [0, 1, 0], [0, 0, 1], 10, 7), sheet([0, 10, 0], [1, 0, 0], [0, 0, 1], 10, 7), sheet([10, 0, 0], [0, 1, 0], [0, 0, 1], 10, 7));
sub flaps { my $t = shift; map { my ($a, $b, $ax, $ay, $in, $into) = @$_; my $turn = turn($_, $t); my ($c, $s) = (cos $turn, sin $turn); sheet([$a, $b, 7], [$ax, $ay, 0], [$in * $c, $into * $c, $s], 10, 5) } @SIDE{sort keys %SIDE} }

my @p; my $level = 0; for my $i (0 .. $PIECES - 1) { push @p, { at => [$any->(1, 9), $any->(1, 9), $any->(3, 12)], v => [0, 0, 0], w => [0, 0, 0], shape => $i % 3, axes => [map { [map { $any->(-1, 1) } 0 .. 2] } 0 .. 1] } }
sub cross { my ($a, $b) = @_; [$a->[1] * $b->[2] - $a->[2] * $b->[1], $a->[2] * $b->[0] - $a->[0] * $b->[2], $a->[0] * $b->[1] - $a->[1] * $b->[0]] }
sub unit { my $a = shift; my $l = sqrt($a->[0] ** 2 + $a->[1] ** 2 + $a->[2] ** 2) || 1; [map { $_ / $l } @$a] }
sub square { my $p = shift; my $x = unit($p->{axes}[0]); $p->{axes} = [$x, unit(cross(unit(cross($x, $p->{axes}[1])), $x))] } square($_) for @p;

# Pushes a piece out of what it touches, which moves as said, and rubs.
sub push_out { my ($p, $nx, $ny, $nz, $deep, $mx, $my, $mz) = @_; my $at = $p->{at}; $at->[0] += $nx * $deep; $at->[1] += $ny * $deep; $at->[2] += $nz * $deep;
    my $b = $p->{was}; my ($dx, $dy, $dz) = ($at->[0] - $b->[0] - $mx, $at->[1] - $b->[1] - $my, $at->[2] - $b->[2] - $mz); my $n = $dx * $nx + $dy * $ny + $dz * $nz; $dx -= $n * $nx; $dy -= $n * $ny; $dz -= $n * $nz;
    my $slide = sqrt($dx * $dx + $dy * $dy + $dz * $dz) or return; my $most = $FRICTION * $deep; my $k = $slide < $most ? 1 : $most / $slide; $at->[0] -= $dx * $k; $at->[1] -= $dy * $k; $at->[2] -= $dz * $k; $p->{on} = [$nx, $ny, $nz] }
sub by_sheet { my ($p, $s) = @_; my $at = $p->{at}; my ($ox, $oy, $oz, $ux, $uy, $uz, $vx, $vy, $vz, $long, $wide) = @$s; my ($x, $y, $z) = ($at->[0] - $ox, $at->[1] - $oy, $at->[2] - $oz);
    my $a = $x * $ux + $y * $uy + $z * $uz; my $b = $x * $vx + $y * $vy + $z * $vz; $a = $a < 0 ? 0 : $a > $long ? $long : $a; $b = $b < 0 ? 0 : $b > $wide ? $wide : $b;
    $x -= $a * $ux + $b * $vx; $y -= $a * $uy + $b * $vy; $z -= $a * $uz + $b * $vz; my $far = $x * $x + $y * $y + $z * $z; return if $far >= $THICK * $THICK || $far < 1e-9; $far = sqrt $far; local $FRICTION = $SMOOTH; push_out($p, $x / $far, $y / $far, $z / $far, $THICK - $far, 0, 0, 0) }
# The top is a bit round, so that nothing stays on it.
sub by_block { my ($p, $bx, $by, $z0, $z1, $rise, $round) = @_; my $at = $p->{at}; my @in = ($at->[0] - $bx->[0] + $THICK, $bx->[1] + $THICK - $at->[0], $at->[1] - $by->[0] + $THICK, $by->[1] + $THICK - $at->[1], $z1 + $THICK - $at->[2]); my $least = 0;
    for (0 .. 4) { return if $in[$_] <= 0; $least = $_ if $in[$_] < $in[$least] } return if $at->[2] < $z0 - $THICK; my $under = $at->[2] - $z0 + $THICK; return push_out($p, 0, 0, -1, $under * .3, 0, 0, $rise) if $under < $in[$least] && $at->[2] < $z0;
    my @n = ([-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, 1])[$least]; my $n = $n[0]; $n = unit([($at->[0] - ($bx->[0] + $bx->[1]) / 2) * .2, ($at->[1] - ($by->[0] + $by->[1]) / 2) * .3 + .5, 1]) if $least == 4 && $round; local $FRICTION = $round && $least == 4 ? 0 : $FRICTION; push_out($p, @$n, $in[$least], 0, 0, $rise) }

sub step { my ($t, $settling) = (@_, 0); my ($z, $before) = (height($t), height($t - $STEP)); my @sheets = $settling == 1 ? @WALLS : (@WALLS, flaps($t)); my $slow = exp(-$AIR * $STEP); my %near;
    for my $p (@p) { my ($v, $at) = @$p{qw(v at)}; $p->{was} = [@$at]; $v->[2] -= $GRAVITY * $STEP; $_ *= $slow for @$v; $at->[$_] += $v->[$_] * $STEP for 0 .. 2; $p->{on} = undef }
    for my $i (0 .. $#p) { my $at = $p[$i]{at}; push @{ $near{join ',', map { int($at->[$_] / 2 + 50) } 0 .. 2} }, $i }
    my @pairs; for my $key (sort keys %near) { my ($a, $b, $c) = split /,/, $key; my $mine = $near{$key};
        for my $d ([0, 0, 0], [1, 0, 0], [-1, 1, 0], [0, 1, 0], [1, 1, 0], (map { my $x = $_; map { [$x, $_, 1] } -1 .. 1 } -1 .. 1)) { my $other = $near{join ',', $a + $d->[0], $b + $d->[1], $c + $d->[2]} or next; my $same = $mine == $other; for my $i (@$mine) { for my $j (@$other) { push @pairs, [$i, $j] if !$same || $i < $j } } } }
    for (1 .. $TURNS) {
        for (@pairs) { my ($p, $q) = @p[@$_]; my ($a, $b) = ($p->{at}, $q->{at}); my ($x, $y, $z) = ($a->[0] - $b->[0], $a->[1] - $b->[1], $a->[2] - $b->[2]); my $far = $x * $x + $y * $y + $z * $z; next if $far >= 4 * $R * $R || $far < 1e-9; $far = sqrt $far; my $deep = (2 * $R - $far) / 2; $_ /= $far for $x, $y, $z;
            my ($pw, $qw) = ($p->{was}, $q->{was}); push_out($p, $x, $y, $z, $deep, map { $b->[$_] - $qw->[$_] } 0 .. 2); push_out($q, -$x, -$y, -$z, $deep, map { $a->[$_] - $pw->[$_] } 0 .. 2) }
        for my $p (@p) { my $at = $p->{at}; by_block($p, $ANVIL[0], $ANVIL[1], $z, $z + $ANVIL[2], ($z - $before), 1); by_block($p, $HORN[0], $HORN[1], $z + $HORN[2][0], $z + $HORN[2][1], $z - $before, 1) if $z + $HORN[2][0] > 6;
            by_sheet($p, $_) for @sheets; my $inside = $at->[0] > 0 && $at->[0] < 10 && $at->[1] > 0 && $at->[1] < 10; my $ground = $inside ? $BOTTOM : 0;
            push_out($p, 0, 0, 1, $ground + $THICK - $at->[2], 0, 0, 0) if $at->[2] < $ground + $THICK && ($inside || ($at->[0] > $FLOOR{x}[0] && $at->[0] < $FLOOR{x}[1] && $at->[1] > $FLOOR{y}[0] && $at->[1] < $FLOOR{y}[1]));
            by_block($p, $DESK[0], $DESK[1], @{ $DESK[2] }, 0, 0) if $at->[1] > 10 } }
    for my $p (@p) { my ($at, $was, $v) = @$p{qw(at was v)}; my $moved = 0; $moved += ($at->[$_] - $was->[$_]) ** 2 for 0 .. 2; @$at = @$was if $moved < .0015 ** 2; $v->[$_] = ($at->[$_] - $was->[$_]) / $STEP for 0 .. 2; my $fast = sqrt($v->[0] ** 2 + $v->[1] ** 2 + $v->[2] ** 2); if ($fast > 26) { $_ *= 26 / $fast for @$v }
        # It rolls on what it touches, not as much as a ball, and turns on its own in the air.
        if ($p->{on}) { $_ *= .992 for @$v; my $roll = cross($p->{on}, $v); $p->{w} = [map { $p->{w}[$_] * .8 + $roll->[$_] / $R * .2 * .7 } 0 .. 2]; if ($fast < .5) { $_ *= .9 for @$v; $p->{w} = [0, 0, 0] } }
        next if $settling; for my $axis (@{ $p->{axes} }) { my $d = cross($p->{w}, $axis); $axis->[$_] += $d->[$_] * $STEP for 0 .. 2 } square($p) } }

# The box is filled as anyone would: they are poured in, what is over the edge is taken away and it is
# closed. So nothing pushes the lid, and nothing moves until the anvil does.
{ my $whole = $R; for my $n (1 .. 1.8 / $STEP) { my $k = $n * $STEP / .6; $R = $whole * ($k < 1 ? .4 + .6 * $k : 1); step(0, 1); for my $at (map { $_->{at} } @p) { $_ = $_ < $THICK ? $THICK : $_ > 10 - $THICK ? 10 - $THICK : $_ for @$at[0, 1] } } }
@p = grep { $_->{at}[2] < 7 - $THICK } @p; step(0, 2) for 1 .. .8 / $STEP; die "The seed $seed does not close\n" if grep { my $a = $_->{at}; $a->[2] > 7 || grep { $_ < 0 || $_ > 10 } @$a[0, 1] } @p;
my @frames; my $each = int(1 / $FRAMES / $STEP + .5); my $steps = int($SECONDS / $STEP);
# The line of a piece: an S, a C or a short one.
my @SHAPES = ([[-.42, -.3], [-.1, -.42], [.02, 0], [.12, .42], [.44, .28]], [[.3, -.42], [-.18, -.4], [-.42, 0], [-.18, .4], [.3, .42]], [[-.38, .1], [-.2, -.1], [0, -.16], [.2, -.1], [.38, .1]]);
sub seen { my ($x, $y, $z) = @_; (($x - $y) * 8.66025, ($x + $y) * 5 - $z * 10) }
for my $n (0 .. $steps) { if ($n % $each == 0) { my $z = height($n * $STEP);
        push @frames, [map { my ($at, $a, $b) = ($_->{at}, @{ $_->{axes} }); my @line = map { my ($i, $j) = @$_; seen(map { $at->[$_] + $a->[$_] * $i + $b->[$_] * $j } 0 .. 2) } @{ $SHAPES[$_->{shape}] };
            # Whether the anvil is in front of it, and if not, whether the box is.
            my @far = ($ANVIL[0][0] - $at->[0], $ANVIL[1][0] - $at->[1], $z - $at->[2], $at->[0] - $ANVIL[0][1], $at->[1] - $ANVIL[1][1], $at->[2] - $z - $ANVIL[2]); my $most = 0; $far[$_] > $far[$most] and $most = $_ for 1 .. 5; my $in = $at->[0] < 10.2 && $at->[1] < 10.2; my $behind = $most < 3 || $at->[0] > $ANVIL[0][1] && $at->[1] < $HORN[1][0] && $at->[2] > $z + 2;
            { line => \@line, layer => $behind && $in ? 0 : $in ? 1 : 2, depth => $at->[0] + $at->[1] + $at->[2], at => [@$at] } } @p] }
    step($n * $STEP) }
my $last = $frames[-1]; my ($out, $lost) = (0, 0); my $before = grep { $_->{at}[2] < 2 && $_->{at}[1] > 10 && $_->{at}[0] > 0 } @$last; for (@$last) { my $at = $_->{at}; $out++ if $at->[2] < 2; $lost++ if $at->[2] < 0 } my $still = 0; for my $i (0 .. $#p) { my ($a, $b) = ($frames[-1][$i]{at}, $frames[-4][$i]{at}); $still++ if abs($a->[0] - $b->[0]) + abs($a->[1] - $b->[1]) + abs($a->[2] - $b->[2]) > .1 }
my $first = int($RISES * $FRAMES); my $early = 0; for my $i (0 .. $#p) { my ($a, $b) = ($frames[0][$i]{at}, $frames[$first][$i]{at}); my $far = sqrt(($a->[0] - $b->[0]) ** 2 + ($a->[1] - $b->[1]) ** 2 + ($a->[2] - $b->[2]) ** 2); $early = $far if $far > $early }
my $fast = 0; for my $f (1 .. $#frames) { for my $i (0 .. $#p) { my $up = ($frames[$f][$i]{at}[2] - $frames[$f - 1][$i]{at}[2]) * $FRAMES; $fast = $up if $up > $fast } } my $over = grep { my $a = $_->{at}; $_->{layer} == 1 && $a->[2] > 6.9 } @$last;
warn sprintf("%d pieces, before the anvil they move %.2f, up at %.1f at most, %d before the anvil at the end; ", scalar @p, $early, $fast, $over), "seed $seed: $out on the floor, $before of them before the box, $still still moving, on the flaps ", scalar(grep { my $a = $_->{at}; $a->[2] > 2 && ($a->[0] > 10 || $a->[1] > 10 || $a->[0] < 0 || $a->[1] < 0) } @$last), ", over the anvil ", scalar(grep { $_->{at}[2] > 10.8 } @$last), "\n"; die "The seed $seed loses $lost\n" if $lost;

# Those that fall behind the box would be behind the desk too, and those that end on the edge of the box,
# before the anvil, would hide it: they are left out. Nothing leans on them.
my @kept = grep { my $i = $_; !($last->[$i]{layer} && $last->[$i]{at}[2] > 6.9) && !grep { my $a = $_->[$i]{at}; $a->[0] < -.5 && $a->[1] < 11 && $a->[2] < 5 } @frames } 0 .. $#p; $_ = [@$_[@kept]] for @frames; @p = @p[@kept]; warn scalar(@kept), " are left\n";

# A layer lasts some frames, or it is as the one before.
for my $i (0 .. $#p) { my $had = $frames[0][$i]{layer}; for my $f (1 .. $#frames) { my $now = $frames[$f][$i]{layer}; next if $now == $had; if (grep { $_ <= $#frames && $frames[$_][$i]{layer} != $now } $f + 1 .. $f + 3) { $frames[$f][$i]{layer} = $had } else { $had = $now } } }
# Those that nobody ever sees are not written: they are under the others all the time.
my %shown; for my $f (grep { $_ % 4 == 0 } 0 .. $#frames) { my %top; my $all = $frames[$f]; for my $i (sort { $all->[$a]{layer} <=> $all->[$b]{layer} || $all->[$a]{depth} <=> $all->[$b]{depth} } 0 .. $#p) { my ($x, $y) = seen(@{ $all->[$i]{at} }); for my $dx (-3 .. 3) { for my $dy (-3 .. 3) { next if $dx * $dx + $dy * $dy > 7; $top{int($x / 2 + $dx + 200) . ',' . int($y / 2 + $dy + 200)} = $i } } } my %count; $count{$_}++ for values %top; $shown{$_}++ for grep { $count{$_} > 3 } keys %count }
open my $file, '>', "$FindBin::Bin/pack.txt" or die $!; print $file "$FRAMES $RISES $FOR ", $HIGH - $LOW, "\n";
for my $i (sort { $a <=> $b } keys %shown) { my @mine = map { $_->[$i] } @frames; my $depth = 0; $depth += $_->{depth} / @mine for @mine;
    my @layers; for my $f (0 .. $#mine) { push @layers, "$f:$mine[$f]{layer}" if !$f || $mine[$f]{layer} != $mine[$f - 1]{layer} }
    # Only the moments that are not halfway between their neighbours.
    my @keys = (0); my $from = 0; while ($from < $#mine) { my $to = $from + 1; REACH: while ($to < $#mine) { my $next = $to + 1; for my $f ($from + 1 .. $to) { my $k = ($f - $from) / ($next - $from); for (0 .. 9) { last REACH if abs($mine[$from]{line}[$_] * (1 - $k) + $mine[$next]{line}[$_] * $k - $mine[$f]{line}[$_]) > .8 } } $to = $next } push @keys, $to; $from = $to }
    print $file join('|', sprintf('%.1f', $depth), join(' ', @layers), map { "$_ " . join ' ', map { sprintf '%.0f', $_ } @{ $mine[$_]{line} } } @keys), "\n" }
