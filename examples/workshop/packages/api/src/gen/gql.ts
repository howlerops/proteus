/* eslint-disable */
import * as types from './graphql';



/**
 * Map of all GraphQL operations in the project.
 *
 * This map has several performance disadvantages:
 * 1. It is not tree-shakeable, so it will include all operations in the project.
 * 2. It is not minifiable, so the string of a GraphQL query will be multiple times inside the bundle.
 * 3. It does not support dead code elimination, so it will add unused operations.
 *
 * Therefore it is highly recommended to use the babel or swc plugin for production.
 * Learn more about it here: https://the-guild.dev/graphql/codegen/plugins/presets/preset-client#reducing-bundle-size
 */
type Documents = {
    "\n  query Jobs {\n    jobs {\n      id\n      bike\n      work\n      due\n      daysLate\n      customer { id name }\n    }\n  }\n": typeof types.JobsDocument,
    "\n  query Customers {\n    customers { id name phone note }\n  }\n": typeof types.CustomersDocument,
};
const documents: Documents = {
    "\n  query Jobs {\n    jobs {\n      id\n      bike\n      work\n      due\n      daysLate\n      customer { id name }\n    }\n  }\n": types.JobsDocument,
    "\n  query Customers {\n    customers { id name phone note }\n  }\n": types.CustomersDocument,
};

/**
 * The graphql function is used to parse GraphQL queries into a document that can be used by GraphQL clients.
 */
export function graphql(source: "\n  query Jobs {\n    jobs {\n      id\n      bike\n      work\n      due\n      daysLate\n      customer { id name }\n    }\n  }\n"): typeof import('./graphql').JobsDocument;
/**
 * The graphql function is used to parse GraphQL queries into a document that can be used by GraphQL clients.
 */
export function graphql(source: "\n  query Customers {\n    customers { id name phone note }\n  }\n"): typeof import('./graphql').CustomersDocument;


export function graphql(source: string) {
  return (documents as any)[source] ?? {};
}
