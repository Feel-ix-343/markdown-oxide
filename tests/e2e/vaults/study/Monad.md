---
aliases: [monads]
tags: [ct/monads]
---
# Monad

A monad on a category C is an endofunctor T with a unit from the identity to T and a multiplication from T T to T that satisfy associativity and unit laws. ^mdef

## Definition

A monad is a [[Monoid]] in the category of endofunctors, with composition as the tensor. Concretely: T, eta: Id => T and mu: TT => T with mu . T mu = mu . mu T and mu . T eta = mu . eta T = id. ^mlaws

## Examples

- The list monad on Set (free monoid).
- The powerset monad.
- Every adjunction F -| G gives the monad G F, see [[Adjoint functors#Properties]].

## In Haskell

```haskell
-- [[NotALink]] and #notatag are inside a code block
instance Monad [] where
  xs >>= f = concatMap f xs
```

## Related

- [[Kleisli category]]
- [[Eilenberg–Moore category]]
- [[Algebra over a monad]]
- [[Comonad]]
