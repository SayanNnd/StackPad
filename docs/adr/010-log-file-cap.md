# ADR-010: Cap saved log files

Cap each per-instance log file at 20 MB. If output exceeds the cap, write a truncation marker to the file and stop saving further lines to it. Keep streaming live output; the cap applies only to the saved file.

This bounds disk use per file without hiding output from someone watching a running instance.
