using System;

namespace GameCult.Thing.Contract;

/// <summary>A value was outside its Thing 3 domain. Names the domain and its bound, never the value.</summary>
public sealed class ThingDomainException : Exception
{
    public ThingDomainException(string domain, string bound) : base($"{domain} must be {bound}")
    {
        Domain = domain;
        Bound = bound;
    }

    /// <summary>The domain that refused.</summary>
    public string Domain { get; }

    /// <summary>The bound that was not met.</summary>
    public string Bound { get; }
}
