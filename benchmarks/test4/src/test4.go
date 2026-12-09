package main

import (
    "fmt"
    "io"
    "math/bits"
    "os"
)

type summary struct {
    bins [8]uint64
    count, runs, longest, current uint64
    previous int
    hash uint32
}

func (s *summary) add(chunk []byte) {
    for _, b := range chunk {
        s.bins[b>>5]++
        if s.previous == int(b) {
            s.current++
        } else {
            s.runs++
            s.current = 1
        }
        s.previous = int(b)
        if s.current > s.longest {
            s.longest = s.current
        }
        s.count++
        s.hash = bits.RotateLeft32(s.hash ^ uint32(b), 5) + 0x9e3779b9
    }
}

func main() {
    s := summary{previous: -1, hash: 0x243f6a88}
    var buf [4096]byte
    for {
        n, err := os.Stdin.Read(buf[:])
        s.add(buf[:n])
        if err == io.EOF {
            break
        }
        if err != nil {
            os.Exit(1)
        }
    }
    fmt.Printf("%d %d %d %08x", s.count, s.runs, s.longest, s.hash)
    for _, count := range s.bins {
        fmt.Printf(" %d", count)
    }
    fmt.Println()
}
