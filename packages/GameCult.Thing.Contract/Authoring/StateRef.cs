using System;
using System.Collections.Generic;
using System.Collections.Immutable;
using System.Linq.Expressions;
using System.Reflection;
using GameCult.Caching;
using GameCult.Thing.Contract.Authoring;
using MessagePack;

namespace GameCult.Thing.Contract
{
    public sealed partial class StateRef
    {
        public static StateRef<T> Of<T>(string? providerId, string recordKey, string? schemaName = null) =>
            new(providerId, ResolveSchemaName(typeof(T), schemaName), recordKey);

        public static StateRef<T> Of<T>(string recordKey) =>
            Of<T>(null, recordKey, null);

        public static RecordsSource Records<T>(string? providerId, string keyPrefix, string? schemaName = null) =>
            new(
                providerId,
                ResolveSchemaName(typeof(T), schemaName),
                __CultgenDomain.Present(keyPrefix, nameof(keyPrefix)));

        internal static string ResolveSchemaName(Type type, string? explicitSchemaName)
        {
            if (type is null) throw new ArgumentNullException(nameof(type));
            if (explicitSchemaName is not null)
            {
                if (string.IsNullOrWhiteSpace(explicitSchemaName))
                {
                    throw new ArgumentException("Schema name must be non-empty.", nameof(explicitSchemaName));
                }

                return explicitSchemaName;
            }

            var attr = type.GetCustomAttribute<CultDocumentAttribute>();
            if (attr is null)
            {
                throw new InvalidOperationException(
                    $"Type {type.FullName} is not marked with [CultDocument]; pass an explicit schemaName.");
            }

            return attr.SchemaName;
        }
    }
}

namespace GameCult.Thing.Contract.Authoring
{
    /// <summary>Compile-time typed reference to a provider state record for zero-magic-string member bindings.</summary>
    public sealed class StateRef<T>
    {
        public StateRef(string? providerId, string schemaName, string recordKey)
        {
            if (string.IsNullOrWhiteSpace(schemaName))
            {
                throw new ArgumentException("Schema name must be non-empty.", nameof(schemaName));
            }

            if (string.IsNullOrWhiteSpace(recordKey))
            {
                throw new ArgumentException("Record key must be non-empty.", nameof(recordKey));
            }

            ProviderId = providerId;
            SchemaName = schemaName;
            RecordKey = recordKey;
            Source = new GameCult.Thing.Contract.StateRef(providerId, schemaName, recordKey);
        }

        public string? ProviderId { get; }
        public string SchemaName { get; }
        public string RecordKey { get; }
        public GameCult.Thing.Contract.StateRef Source { get; }

        public Bind<TProp> Bind<TProp>(Expression<Func<T, TProp>> selector) =>
            new(new Bind(Source, ResolveMemberPath(selector), null));

        public Bind<string> Bind<TProp>(Expression<Func<T, TProp>> selector, Format format) =>
            new(new Bind(
                Source,
                ResolveMemberPath(selector),
                format ?? throw new ArgumentNullException(nameof(format))));

        public Bind<string> Bind<TProp>(
            Expression<Func<T, TProp>> selector,
            int precision,
            bool percent = false,
            string? unit = null) =>
            new(new Bind(Source, ResolveMemberPath(selector), new NumberFormat(precision, percent, unit)));

        public Bind<TProp> Field<TProp>(Expression<Func<T, TProp>> selector) => Bind(selector);

        public Bind<string> Field<TProp>(Expression<Func<T, TProp>> selector, Format format) =>
            Bind(selector, format);

        public Bind<string> Field<TProp>(
            Expression<Func<T, TProp>> selector,
            int precision,
            bool percent = false,
            string? unit = null) =>
            Bind(selector, precision, percent, unit);

        public CollectionSource Collection<TItem>(Expression<Func<T, TItem>> selector, Format? format = null) =>
            new CollectionSourceMember(Source, ResolveMemberPath(selector), format);

        internal static MemberPath ResolveMemberPath(LambdaExpression selector)
        {
            if (selector is null) throw new ArgumentNullException(nameof(selector));
            var rootParam = selector.Parameters.Count == 1
                ? selector.Parameters[0]
                : throw new ArgumentException("Selector must take exactly one parameter.", nameof(selector));

            var steps = new List<MemberStep>();
            var current = UnwrapConvert(selector.Body);

            while (current != rootParam)
            {
                switch (current)
                {
                    case MemberExpression memberExpr when memberExpr.Expression is not null:
                        steps.Add(new MemberName(ResolveMemberName(memberExpr.Member)));
                        current = UnwrapConvert(memberExpr.Expression);
                        break;

                    case BinaryExpression { NodeType: ExpressionType.ArrayIndex } arrayIndex:
                        steps.Add(new MemberIndex(ExtractConstantIndex(arrayIndex.Right)));
                        current = UnwrapConvert(arrayIndex.Left);
                        break;

                    case MethodCallExpression { Method.Name: "get_Item", Object: not null } indexer
                        when indexer.Arguments.Count == 1:
                        steps.Add(new MemberIndex(ExtractConstantIndex(indexer.Arguments[0])));
                        current = UnwrapConvert(indexer.Object);
                        break;

                    default:
                        throw new ArgumentException(
                            $"Selector '{selector}' must be a member access chain rooted at parameter '{rootParam.Name}'.",
                            nameof(selector));
                }
            }

            if (steps.Count == 0)
            {
                throw new ArgumentException("Selector must access at least one member.", nameof(selector));
            }

            steps.Reverse();
            return new MemberPath(steps.ToImmutableArray());
        }

        private static Expression UnwrapConvert(Expression expr)
        {
            while (expr is UnaryExpression unary &&
                   (unary.NodeType == ExpressionType.Convert ||
                    unary.NodeType == ExpressionType.ConvertChecked ||
                    unary.NodeType == ExpressionType.TypeAs))
            {
                expr = unary.Operand;
            }

            return expr;
        }

        private static string ResolveMemberName(MemberInfo member)
        {
            if (member.GetCustomAttribute<IgnoreMemberAttribute>() is not null)
            {
                throw new ArgumentException(
                    $"Member '{member.DeclaringType?.Name}.{member.Name}' is marked [IgnoreMember] and cannot be bound.",
                    nameof(member));
            }

            var keyAttr = member.GetCustomAttribute<KeyAttribute>();
            var msgPackObj = member.DeclaringType?.GetCustomAttribute<MessagePackObjectAttribute>();
            if (msgPackObj is not null && (msgPackObj.KeyAsPropertyName || keyAttr?.IntKey is null))
            {
                throw new ArgumentException(
                    $"Member '{member.DeclaringType?.Name}.{member.Name}' on [MessagePackObject] must declare an integer [Key(n)] attribute.",
                    nameof(member));
            }

            return member.Name;
        }

        private static int ExtractConstantIndex(Expression indexExpr)
        {
            if (UnwrapConvert(indexExpr) is ConstantExpression { Value: int index } && index >= 0)
            {
                return index;
            }

            throw new ArgumentException(
                "Collection indexers in Bind selectors must use a non-negative integer constant.",
                nameof(indexExpr));
        }
    }
}
